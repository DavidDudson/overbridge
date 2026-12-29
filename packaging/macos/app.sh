#!/bin/sh
# Builds <dir>/Overbridge.app from an ob-gui binary. Needs macOS (sips, iconutil).
set -eu

dir=$1
gui=$2
version=${3%%-*}
here=$(dirname "$0")
app="$dir/Overbridge.app/Contents"

mkdir -p "$app/MacOS" "$app/Resources"
sed "s/@VERSION@/$version/g" "$here/Info.plist.in" >"$app/Info.plist"
cp "$here/launcher.sh" "$app/MacOS/Overbridge"
cp "$gui" "$app/MacOS/ob-gui"
chmod +x "$app/MacOS/Overbridge" "$app/MacOS/ob-gui"

work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
icons="$work/Overbridge.iconset"
mkdir "$icons"
for size in 16 32 128 256 512; do
  sips -z $size $size "$here/icon.png" --out "$icons/icon_${size}x$size.png" >/dev/null
  sips -z $((size * 2)) $((size * 2)) "$here/icon.png" --out "$icons/icon_${size}x$size@2x.png" >/dev/null
done
iconutil -c icns "$icons" -o "$app/Resources/Overbridge.icns"
