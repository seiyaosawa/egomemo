#!/bin/bash
set -euo pipefail
cd "$(dirname "$0")/.."

target=aarch64-apple-darwin
export MACOSX_DEPLOYMENT_TARGET=13.0
cargo build --release --locked --target "$target"

version="$(/usr/libexec/PlistBuddy -c 'Print CFBundleShortVersionString' packaging/Info.plist)"
output="${1:-release}"
mkdir -p "$output"
stage="$(mktemp -d)"
trap 'rm -rf "$stage"' EXIT
image_root="$stage/image"
app="$image_root/Memo Workspace.app"
mkdir -p "$app/Contents/MacOS" "$app/Contents/Resources"
cp packaging/Info.plist "$app/Contents/Info.plist"
cp "${CARGO_TARGET_DIR:-target}/$target/release/egomemo" "$app/Contents/MacOS/egomemo"
/usr/bin/strip -x "$app/Contents/MacOS/egomemo"
cp LICENSE BRANDING.md THIRD-PARTY.md "$app/Contents/Resources/"
if [[ -f packaging/ThirdPartyNotices.txt ]]; then
    cp packaging/ThirdPartyNotices.txt "$app/Contents/Resources/"
fi
ln -s /Applications "$image_root/Applications"
/usr/bin/codesign --force --sign - "$app"
/usr/bin/codesign --verify --strict "$app"

dmg="$output/Memo-Workspace-$version-arm64.dmg"
/usr/bin/hdiutil create -fs HFS+ -volname "Memo Workspace" -srcfolder "$image_root" \
    -format ULFO -ov "$dmg"
/usr/bin/hdiutil verify "$dmg"
shasum -a 256 "$dmg"
