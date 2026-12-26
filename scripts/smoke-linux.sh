#!/usr/bin/env bash
# Installs the freshly built package, starts the app on a virtual screen and removes it again.
set -euo pipefail
sudo apt-get install -y xvfb dbus-x11 imagemagick >/dev/null
sudo apt-get install -y ./src-tauri/target/release/bundle/deb/*.deb
start() { # name, program
  S10_SIMULATE=1 S10_CONFIG_DIR=$(mktemp -d) xvfb-run -a -s '-screen 0 1280x860x24' dbus-run-session -- bash -c '
    "$1" & app=$!
    sleep 15
    kill -0 $app
    import -window root screenshot.png
    kill $app' _ "$1"
  echo "$1 works"
}
chmod +x src-tauri/target/release/bundle/appimage/*.AppImage
export APPIMAGE_EXTRACT_AND_RUN=1
start "$(echo src-tauri/target/release/bundle/appimage/*.AppImage)"
start /usr/bin/s10-studio
sudo apt-get remove -y s10-studio
test ! -e /usr/bin/s10-studio && test ! -e /usr/lib/udev/rules.d/60-s10-studio.rules
