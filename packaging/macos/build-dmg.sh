#!/bin/sh
set -eu

stage_only=0
if [ "${1:-}" = "--stage-only" ]; then
    stage_only=1
    shift
fi

if [ "$#" -ne 3 ]; then
    echo "Usage: $0 [--stage-only] OUTPUT_PATH BACKEND_BINARY DESKTOP_BINARY" >&2
    echo "Builds cortexos.app and a compressed .dmg on macOS 14+ Apple Silicon." >&2
    exit 2
fi

repo=$(CDPATH='' cd -- "$(dirname -- "$0")/../.." && pwd -P)
output=$(realpath -m -- "$1" 2>/dev/null || python3 -c 'import os,sys; print(os.path.abspath(sys.argv[1]))' "$1")
backend=$2
desktop=$3

if [ "$stage_only" -eq 1 ]; then
    app=$output
    rm -rf -- "$app"
else
    work=$(mktemp -d)
    trap 'rm -rf -- "$work"' EXIT
    app="$work/cortexos.app"
fi

contents="$app/Contents"
macos="$contents/MacOS"
resources="$contents/Resources"

mkdir -p "$macos" "$resources/browser-extension" "$resources/hooks" "$resources/doc" "$resources/launchagents"

install -m 755 "$backend" "$macos/cortexos"
# cortex-cli is built by the same cargo build, so it sits beside the backend binary.
install -m 755 "$(dirname -- "$backend")/cortex-cli" "$macos/cortex-cli"
install -m 755 "$desktop" "$macos/cortexos-desktop"
install -m 755 "$repo/packaging/macos/cortexos-launcher" "$macos/cortexos-launcher"
install -m 755 "$repo/packaging/macos/cortexos-maintenance" "$macos/cortexos-maintenance"

version=$(sed -n 's/^version = "\([^"]*\)"/\1/p' "$repo/Cargo.toml" | head -n 1)
sed "s|<string>0.1.0</string>|<string>${version}</string>|g" \
    "$repo/packaging/macos/Info.plist" > "$contents/Info.plist"

cp "$repo"/browser-extension/* "$resources/browser-extension/"
cp "$repo"/hooks/* "$resources/hooks/"
cp "$repo/desktop/atlas/Z-Anatomy-LICENSE.txt" "$resources/doc/Z-Anatomy-LICENSE.txt"
cp "$repo/desktop/atlas/README.md" "$resources/doc/atlas.md"
cp "$repo/desktop/editor/THIRD_PARTY_LICENSES.txt" "$resources/doc/CodeMirror-LICENSES.txt"
cp "$repo/packaging/macos/org.cortexos.maintenance.plist" "$resources/launchagents/org.cortexos.maintenance.plist"

if [ "$stage_only" -eq 1 ]; then
    exit 0
fi

if ! command -v macdeployqt >/dev/null 2>&1; then
    echo "Missing macdeployqt. Install Qt 6 (including Qt Quick and Qt WebEngine) on macOS." >&2
    exit 1
fi

macdeployqt "$app" -qmldir="$repo/desktop" -always-overwrite

if [ -n "${SIGN_IDENTITY:-}" ]; then
    entitlements="$repo/packaging/macos/entitlements.plist"
    codesign --force --deep --options runtime --timestamp \
        --entitlements "$entitlements" --sign "$SIGN_IDENTITY" "$app"
    codesign --verify --deep --strict --verbose=2 "$app"
fi

mkdir -p "$work/dmg-root"
cp -R "$app" "$work/dmg-root/"
ln -s /Applications "$work/dmg-root/Applications"

hdiutil create -volname "cortexos" -srcfolder "$work/dmg-root" -ov -format UDZO "$output"

if [ -n "${SIGN_IDENTITY:-}" ]; then
    codesign --force --timestamp --sign "$SIGN_IDENTITY" "$output"
fi

if [ -n "${NOTARY_PROFILE:-}" ]; then
    xcrun notarytool submit "$output" --keychain-profile "$NOTARY_PROFILE" --wait
    xcrun stapler staple "$output"
fi
