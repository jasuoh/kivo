#!/bin/sh
# Adds Suvo to this user's app menu, with its icon and as a web browser the system can choose; with
# --remove takes it out again. Ships in the package next to `suvo` and points at that copy: run it
# again after moving the folder. Needs no root and downloads nothing.
set -eu

if [ -n "${SUDO_USER:-}" ]; then
  echo "run this without sudo: the entry goes into your own app menu" >&2
  exit 1
fi

# As the specification says, a relative XDG_DATA_HOME does not count.
case ${XDG_DATA_HOME:-} in
  /*) data=$XDG_DATA_HOME ;;
  *) data=$HOME/.local/share ;;
esac
entry=$data/applications/suvo.desktop
icon=$data/icons/hicolor/scalable/apps/suvo.svg

# Not every desktop has the tool; without it the menu can take until the next login.
refresh() {
  if command -v update-desktop-database >/dev/null; then
    update-desktop-database -q "$data/applications" || true
  fi
}

case ${1:-} in
  '') ;;
  --remove)
    rm -f "$entry" "$icon"
    refresh
    echo "Suvo is no longer in the app menu."
    exit
    ;;
  *)
    echo "usage: $0 [--remove]" >&2
    exit 2
    ;;
esac

dir=$(CDPATH="" cd -- "$(dirname -- "$0")" && pwd)
[ -x "$dir/suvo" ] || {
  echo "no suvo in $dir" >&2
  exit 1
}
# These would need escapes in the entry.
case $dir in
  *[\"\`\$\\%]* | *"
"*)
    echo "the folder's name has a character an app menu entry cannot hold: $dir" >&2
    exit 1
    ;;
esac
# Quotes only where they are needed: without a desktop, `xdg-open` takes them for part of the name.
case $dir in
  *[!A-Za-z0-9/._-]*) exec="\"$dir/suvo\"" ;;
  *) exec=$dir/suvo ;;
esac

mkdir -p "$(dirname "$entry")" "$(dirname "$icon")"
cp "$dir/suvo.svg" "$icon"
cat >"$entry" <<EOF
[Desktop Entry]
Type=Application
Name=Suvo
GenericName=Web Browser
Comment=Browse the web without background noise
Exec=$exec %U
Icon=suvo
Terminal=false
Categories=Network;WebBrowser;
MimeType=x-scheme-handler/http;x-scheme-handler/https;
StartupWMClass=suvo
EOF
refresh
echo "Suvo is in the app menu: $entry"
