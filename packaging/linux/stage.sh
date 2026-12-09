#!/bin/sh
set -eu

if [ "$#" -ne 3 ]; then
    echo "Usage: $0 STAGING_DIRECTORY BACKEND_BINARY DESKTOP_BINARY" >&2
    exit 2
fi

repo=$(CDPATH='' cd -- "$(dirname -- "$0")/../.." && pwd -P)
prefix=$1/usr
lib=$prefix/lib/cortexos
share=$prefix/share/cortexos

install -Dm755 "$2" "$prefix/bin/cortexos"
# cortex-cli is built by the same cargo build, so it sits beside the backend binary.
install -Dm755 "$(dirname -- "$2")/cortex-cli" "$prefix/bin/cortex-cli"
install -Dm755 "$3" "$lib/cortexos-desktop"
install -Dm755 "$repo/packaging/linux/cortexos-launcher" "$prefix/bin/cortexos-desktop"
install -Dm755 "$repo/packaging/linux/cortexos-browser-host" "$lib/cortexos-browser-host"
install -Dm644 "$repo/packaging/linux/cortexos.desktop" "$prefix/share/applications/cortexos.desktop"
install -Dm644 "$repo/packaging/linux/cortexos.svg" "$prefix/share/icons/hicolor/scalable/apps/cortexos.svg"
install -Dm755 "$repo/packaging/linux/systemd/cortexos-maintenance" "$lib/cortexos-maintenance"
for unit in cortexos-maintenance.service cortexos-maintenance.timer; do
    install -Dm644 "$repo/packaging/linux/systemd/$unit" "$prefix/lib/systemd/user/$unit"
done

for file in "$repo"/browser-extension/* "$repo"/hooks/* "$repo"/adapters/README.md \
    "$repo"/adapters/gnome/* "$repo"/adapters/kwin/metadata.json "$repo"/adapters/kwin/contents/code/*; do
    install -Dm644 "$file" "$share/${file#"$repo"/}"
done

install -Dm644 "$repo/desktop/atlas/Z-Anatomy-LICENSE.txt" "$prefix/share/doc/cortexos/Z-Anatomy-LICENSE.txt"
install -Dm644 "$repo/desktop/atlas/README.md" "$prefix/share/doc/cortexos/atlas.md"
install -Dm644 "$repo/desktop/editor/THIRD_PARTY_LICENSES.txt" "$prefix/share/doc/cortexos/CodeMirror-LICENSES.txt"
