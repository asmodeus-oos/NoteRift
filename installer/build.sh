#!/usr/bin/env bash
# Builds the release executable and the x64 MSI installer into dist/.
#   ./installer/build.sh
# Requires the WiX 3 binaries (candle.exe / light.exe); set WIX to their folder.
set -euo pipefail
cd "$(dirname "$0")/.."

WIX="${WIX:-_setup/wix}"
VERSION="2.0.0"
SIGN="powershell.exe -NoProfile -ExecutionPolicy Bypass -File installer/sign.ps1"

taskkill //IM NoteRift.exe //F >/dev/null 2>&1 || true

echo "==> building NoteRift.exe (release)"
cargo build --release -p noterift

mkdir -p dist
$SIGN -Path target/release/NoteRift.exe
cp -f target/release/NoteRift.exe dist/NoteRift.exe

echo "==> building MSI"
"$WIX/candle.exe" -nologo -arch x64 -dVersion="$VERSION.0" \
  -out dist/NoteRift.wixobj installer/NoteRift.wxs
"$WIX/light.exe" -nologo -ext WixUIExtension -cultures:en-us \
  -out "dist/NoteRift-$VERSION-x64.msi" dist/NoteRift.wixobj
rm -f dist/NoteRift.wixobj

$SIGN -Path "dist/NoteRift-$VERSION-x64.msi"
cp -f installer/signing/NoteRift-SelfSigned.cer dist/

ls -la dist
