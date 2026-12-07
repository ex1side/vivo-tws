PREFIX ?= $(HOME)/.local
BINDIR := $(PREFIX)/bin
UNITDIR := $(HOME)/.config/systemd/user
APPDIR := $(PREFIX)/share/applications
ICONDIR := $(PREFIX)/share/icons/hicolor/scalable/apps

.PHONY: build install uninstall

build:
	cargo build --release

install: build
	install -Dm755 target/release/vivo-tws $(BINDIR)/vivo-tws
	@if [ -f target/release/vivo-tws-gui ]; then install -Dm755 target/release/vivo-tws-gui $(BINDIR)/vivo-tws-gui; fi
	ln -sf vivo-tws $(BINDIR)/vivo-anc
	install -d $(UNITDIR)
	sed 's|/usr/bin/vivo-tws|$(BINDIR)/vivo-tws|' dist/vivo-tws.service > $(UNITDIR)/vivo-tws.service
	install -Dm644 dist/vivo-tws-gui.desktop $(APPDIR)/vivo-tws-gui.desktop
	install -Dm644 dist/vivo-tws.svg $(ICONDIR)/vivo-tws.svg
	-systemctl --user daemon-reload
	@echo
	@echo "Installed. Start the service with:"
	@echo "  systemctl --user daemon-reload && systemctl --user enable --now vivo-tws"

uninstall:
	-systemctl --user disable --now vivo-tws
	rm -f $(BINDIR)/vivo-tws $(BINDIR)/vivo-tws-gui $(BINDIR)/vivo-anc
	rm -f $(UNITDIR)/vivo-tws.service $(APPDIR)/vivo-tws-gui.desktop $(ICONDIR)/vivo-tws.svg
	-systemctl --user daemon-reload
