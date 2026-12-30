#!/usr/bin/env bash
set -euo pipefail

echo "Installing ryzencontrold and ryzencontrol..."
sudo install -m 0755 target/release/ryzencontrold /usr/bin/ryzencontrold
sudo install -m 0755 target/release/ryzencontrol /usr/bin/ryzencontrol
sudo install -m 0644 packaging/ryzencontrold.service /usr/lib/systemd/system/ryzencontrold.service
sudo install -m 0644 packaging/ryzencontrol.desktop /usr/share/applications/ryzencontrol.desktop
sudo install -m 0644 src-tauri/icons/icon.png /usr/share/icons/hicolor/64x64/apps/ryzencontrol.png
sudo systemctl daemon-reload
sudo systemctl enable --now ryzencontrold.service
echo "Done. Launch GUI with: ryzencontrol"
