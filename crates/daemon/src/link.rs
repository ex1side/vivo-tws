//! Bluetooth link manager: finds the earbuds, follows their connection state
//! and keeps an RFCOMM session open while they are connected.

use std::time::Duration;

use bluer::rfcomm::{Profile, ProfileHandle, Role, SocketAddr, Stream};
use bluer::{Adapter, AdapterEvent, Address, Device, DeviceEvent, DeviceProperty};
use futures_util::StreamExt;
use tokio::sync::watch;
use vivo_proto::State;

use crate::cache::Cache;
use crate::config::Config;
use crate::session::{Session, SessionHandle};

/// vivo control service (Qualcomm GAIA framework UUID).
pub const SERVICE_UUID: &str = "00000837-d102-11e1-9b23-00025b00a5a5";

const RESCAN: Duration = Duration::from_secs(30);
const PROFILE_TIMEOUT: Duration = Duration::from_secs(5);

/// Choose the earbuds among `(mac, name, connected)` candidates.
pub fn pick_device(candidates: &[(String, String, bool)], configured: Option<&str>) -> Option<usize> {
    if let Some(mac) = configured {
        return candidates.iter().position(|(m, _, _)| m.eq_ignore_ascii_case(mac));
    }
    let is_vivo = |name: &str| {
        let n = name.to_ascii_lowercase();
        n.contains("vivo") || n.contains("iqoo")
    };
    candidates
        .iter()
        .position(|(_, n, connected)| *connected && is_vivo(n))
        .or_else(|| candidates.iter().position(|(_, n, _)| is_vivo(n)))
}

/// Cached channel first, then 11 (TWS 4), 13, then 1..=30.
pub fn channel_order(cached: Option<u8>) -> Vec<u8> {
    let mut out: Vec<u8> = Vec::with_capacity(31);
    for ch in cached.into_iter().chain([11, 13]).chain(1..=30) {
        if !out.contains(&ch) {
            out.push(ch);
        }
    }
    out
}

pub fn backoff(attempt: u32) -> Duration {
    Duration::from_secs((2u64 << attempt.min(5)).min(30))
}

/// Run forever: publish link state into `state`, the live session into `handle_slot`.
pub async fn run_link(
    cfg: watch::Receiver<Config>,
    state: watch::Sender<State>,
    handle_slot: watch::Sender<Option<SessionHandle>>,
) {
    let mut attempt = 0;
    loop {
        match link_once(&cfg, &state, &handle_slot).await {
            Ok(()) => attempt = 0,
            Err(e) => {
                eprintln!("vivo-tws: {e}");
                state.send_modify(|s| s.connected = false);
                tokio::time::sleep(backoff(attempt)).await;
                attempt += 1;
            }
        }
    }
}

async fn link_once(
    cfg: &watch::Receiver<Config>,
    state: &watch::Sender<State>,
    handle_slot: &watch::Sender<Option<SessionHandle>>,
) -> Result<(), String> {
    let session = bluer::Session::new()
        .await
        .map_err(|e| format!("bluetooth unavailable: {e}"))?;
    let adapter = session
        .default_adapter()
        .await
        .map_err(|e| format!("no bluetooth adapter: {e}"))?;
    let mut adapter_events = adapter.events().await.map_err(|e| e.to_string())?;

    if !adapter.is_powered().await.unwrap_or(false) {
        state.send_modify(|s| s.connected = false);
        // Wait for any adapter change (power on), then rescan.
        let _ = tokio::time::timeout(RESCAN, adapter_events.next()).await;
        return Ok(());
    }

    let configured = cfg.borrow().mac.clone();
    let Some(device) = find_device(&adapter, configured.as_deref()).await else {
        state.send_modify(|s| {
            s.found = false;
            s.connected = false;
        });
        let _ = tokio::time::timeout(RESCAN, wait_device_added(&mut adapter_events)).await;
        return Ok(());
    };

    let mac = device.address().to_string();
    let name = device.alias().await.ok().or(device.name().await.ok().flatten());
    state.send_modify(|s| {
        s.found = true;
        s.mac = Some(mac.clone());
        if name.is_some() {
            s.name = name.clone();
        }
    });

    if !device.is_connected().await.unwrap_or(false) {
        state.send_modify(|s| s.connected = false);
        let mut events = device.events().await.map_err(|e| e.to_string())?;
        let connected = async {
            while let Some(DeviceEvent::PropertyChanged(p)) = events.next().await {
                if matches!(p, DeviceProperty::Connected(true)) {
                    return;
                }
            }
        };
        if tokio::time::timeout(RESCAN, connected).await.is_err() {
            return Ok(()); // rescan: picks up config / pairing changes
        }
    }

    // `_profile` keeps the BlueZ profile registered while the session runs.
    let (stream, _profile) = open_rfcomm(&session, &device).await?;
    let handle = Session::start(stream, state.clone()).await.map_err(|e| e.to_string())?;
    handle_slot.send_replace(Some(handle.clone()));
    tokio::select! {
        _ = handle.closed() => {}
        _ = remember_firmware(state, &mac) => {}
    }
    handle_slot.send_replace(None);
    // Earbuds still connected but the control channel dropped: retry with backoff.
    if device.is_connected().await.unwrap_or(false) {
        return Err("control channel closed".into());
    }
    Ok(())
}

/// The earbuds report their firmware only in occasional telemetry: show the cached
/// version until then and cache every new one. Never returns.
async fn remember_firmware(state: &watch::Sender<State>, mac: &str) {
    let mut cache = Cache::load();
    if let Some(fw) = cache.firmware.get(mac).cloned() {
        state.send_if_modified(|s| {
            s.firmware.is_none() && {
                s.firmware = Some(fw);
                true
            }
        });
    }
    let mut rx = state.subscribe();
    loop {
        let fw = rx.borrow_and_update().firmware.clone();
        if let Some(fw) = fw
            && cache.firmware.get(mac) != Some(&fw)
        {
            cache.firmware.insert(mac.to_string(), fw);
            cache.save();
        }
        if rx.changed().await.is_err() {
            std::future::pending::<()>().await;
        }
    }
}

async fn find_device(adapter: &Adapter, configured: Option<&str>) -> Option<Device> {
    let mut devices = Vec::new();
    let mut candidates = Vec::new();
    for addr in adapter.device_addresses().await.ok()? {
        let Ok(dev) = adapter.device(addr) else {
            continue;
        };
        if !dev.is_paired().await.unwrap_or(false) {
            continue;
        }
        let name = dev.alias().await.unwrap_or_default();
        let connected = dev.is_connected().await.unwrap_or(false);
        candidates.push((addr.to_string(), name, connected));
        devices.push(dev);
    }
    pick_device(&candidates, configured).map(|i| devices.swap_remove(i))
}

async fn wait_device_added(events: &mut (impl futures_util::Stream<Item = AdapterEvent> + Unpin)) {
    while let Some(ev) = events.next().await {
        if matches!(ev, AdapterEvent::DeviceAdded(_)) {
            return;
        }
    }
}

/// Let BlueZ resolve the channel through SDP; fall back to probing channels.
async fn open_rfcomm(session: &bluer::Session, device: &Device) -> Result<(Stream, Option<ProfileHandle>), String> {
    match connect_via_profile(session, device).await {
        Ok((stream, handle)) => return Ok((stream, Some(handle))),
        Err(e) => eprintln!("vivo-tws: profile connect failed ({e}), probing channels"),
    }
    let addr: Address = device.address();
    let mut cache = Cache::load();
    let key = addr.to_string();
    for ch in channel_order(cache.channels.get(&key).copied()) {
        match tokio::time::timeout(Duration::from_secs(4), Stream::connect(SocketAddr::new(addr, ch))).await {
            Ok(Ok(stream)) => {
                if cache.channels.get(&key) != Some(&ch) {
                    cache.channels.insert(key, ch);
                    cache.save();
                }
                return Ok((stream, None));
            }
            Ok(Err(e)) if e.kind() == std::io::ErrorKind::ConnectionRefused => continue,
            Ok(Err(e)) => return Err(format!("RFCOMM connect failed: {e}")),
            Err(_) => continue,
        }
    }
    Err("earbuds' control channel not found".into())
}

async fn connect_via_profile(session: &bluer::Session, device: &Device) -> Result<(Stream, ProfileHandle), String> {
    let uuid = SERVICE_UUID.parse().map_err(|e| format!("{e}"))?;
    let profile = Profile {
        uuid,
        name: Some("vivo-tws".into()),
        role: Some(Role::Client),
        require_authentication: Some(false),
        require_authorization: Some(false),
        auto_connect: Some(false),
        ..Default::default()
    };
    let mut handle = session.register_profile(profile).await.map_err(|e| e.to_string())?;
    let connect = device.connect_profile(&uuid);
    let accept = async {
        let req = handle.next().await.ok_or("profile closed")?;
        req.accept().map_err(|e| e.to_string())
    };
    let (conn, stream) = tokio::time::timeout(PROFILE_TIMEOUT, async { tokio::join!(connect, accept) })
        .await
        .map_err(|_| "profile connect timed out".to_string())?;
    conn.map_err(|e| e.to_string())?;
    Ok((stream?, handle))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    #[test]
    fn picks_configured_then_connected_vivo() {
        let c: Vec<(String, String, bool)> = vec![
            ("AA".into(), "Pixel Buds".into(), true),
            ("BB".into(), "vivo TWS 4".into(), false),
            ("CC".into(), "iQOO TWS 1e".into(), true),
        ];
        assert_eq!(pick_device(&c, Some("BB")), Some(1));
        assert_eq!(pick_device(&c, Some("bb")), Some(1));
        assert_eq!(pick_device(&c, None), Some(2));
        assert_eq!(pick_device(&c[..2], None), Some(1));
        assert_eq!(pick_device(&c[..1], None), None);
    }

    #[test]
    fn channel_order_dedups() {
        let o = channel_order(Some(13));
        assert_eq!(&o[..3], &[13, 11, 1]);
        assert_eq!(o.len(), 30);
        assert_eq!(&channel_order(None)[..2], &[11, 13]);
    }

    #[test]
    fn backoff_caps() {
        assert_eq!(backoff(0), Duration::from_secs(2));
        assert_eq!(backoff(1), Duration::from_secs(4));
        assert_eq!(backoff(10), Duration::from_secs(30));
    }
}
