#!/usr/bin/env bash
set -euo pipefail
root=$(mktemp -d)
app="$root/QuarkRec.app"
mkdir -p "$app/Contents/MacOS" "$app/Contents/Resources" packaging/out
lipo -create target/release/quarkrec target/x86_64-apple-darwin/release/quarkrec -output "$app/Contents/MacOS/QuarkRec"
cp packaging/Info.plist "$app/Contents/"
mkdir "$root/App.iconset"
for s in 16 32 128 256 512; do
 sips -z "$s" "$s" packaging/quarkrec.png --out "$root/App.iconset/icon_${s}x${s}.png" >/dev/null
 sips -z "$((s*2))" "$((s*2))" packaging/quarkrec.png --out "$root/App.iconset/icon_${s}x${s}@2x.png" >/dev/null
done
iconutil -c icns "$root/App.iconset" -o "$app/Contents/Resources/App.icns"
codesign --force --sign - --identifier dev.jeanribeiro.QuarkRec "$app"
hdiutil create -volname QuarkRec -srcfolder "$app" -ov -format UDZO packaging/out/QuarkRec-universal.dmg
(cd packaging/out && shasum -a 256 *.dmg > SHA256SUMS.txt)
