#!/bin/sh
# Installs the newest version of S10 Studio on Linux, or updates it:
#   curl -fsSL https://raw.githubusercontent.com/Vanquish1905/Streuner-S10-pro-app/main/install.sh | sh
set -eu
from=${S10_FROM:-https://github.com/Vanquish1905/Streuner-S10-pro-app/releases/latest/download}
have() { command -v "$1" >/dev/null 2>&1; }

main() {
  [ "$(uname -m)" = x86_64 ] || { echo "S10 Studio needs a 64-bit Intel or AMD PC." >&2; exit 1; }
  if have apt-get; then file=S10-Studio.deb
  elif have dnf || have zypper; then file=S10-Studio.rpm
  else file=S10-Studio.AppImage; fi

  tmp=$(mktemp -d)
  trap 'rm -rf "$tmp"' EXIT
  chmod 755 "$tmp" # apt reads the package as another user
  echo "Downloading the newest version..."
  curl -fL --progress-bar -o "$tmp/$file" "$from/$file"
  curl -fsSL -o "$tmp/sums" "$from/SHA256SUMS.txt"
  (cd "$tmp" && grep "  $file\$" sums | sha256sum -c - >/dev/null) || { echo "The download is damaged. Please try again." >&2; exit 1; }

  root=sudo
  [ "$(id -u)" != 0 ] || root=
  case $file in
    *.deb) $root apt-get install -y "$tmp/$file" ;;
    *.rpm) if have dnf; then $root dnf install -y "$tmp/$file"; else $root zypper --non-interactive install --allow-unsigned-rpm "$tmp/$file"; fi ;;
    *) mkdir -p "$HOME/.local/bin" "$HOME/.local/share/applications"
      app="$HOME/.local/bin/S10-Studio.AppImage"
      chmod +x "$tmp/$file"
      mv "$tmp/$file" "$app"
      printf '[Desktop Entry]\nType=Application\nName=S10 Studio\nExec="%s"\nCategories=Utility;\n' "$app" > "$HOME/.local/share/applications/s10-studio.desktop" ;;
  esac
  echo "Done. Open S10 Studio from your app menu."
}

main # everything is in a function, so a cut-off download never runs half of it
