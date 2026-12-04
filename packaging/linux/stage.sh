#!/bin/sh
set -eu

if [ "$#" -ne 3 ]; then
    echo "Usage: $0 STAGING_DIRECTORY BACKEND_BINARY DESKTOP_BINARY" >&2
    exit 2
fi

repo=$(CDPATH='' cd -- "$(dirname -- "$0")/../.." && pwd -P)
prefix=$1/usr
lib=$prefix/lib/corpusbrain
share=$prefix/share/corpusbrain

install -Dm755 "$2" "$prefix/bin/corpusbrain"
install -Dm755 "$3" "$lib/corpusbrain-desktop"
install -Dm755 "$repo/packaging/linux/corpusbrain-launcher" "$prefix/bin/corpusbrain-desktop"
install -Dm755 "$repo/packaging/linux/corpusbrain-browser-host" "$lib/corpusbrain-browser-host"
install -Dm644 "$repo/packaging/linux/corpusbrain.desktop" "$prefix/share/applications/corpusbrain.desktop"
install -Dm755 "$repo/packaging/linux/systemd/corpusbrain-maintenance" "$lib/corpusbrain-maintenance"
for unit in corpusbrain-maintenance.service corpusbrain-maintenance.timer; do
    install -Dm644 "$repo/packaging/linux/systemd/$unit" "$prefix/lib/systemd/user/$unit"
done

install -Dm755 "$repo/packaging/linux/systemd/corpusbrain-maintenance" "$lib/corpusbrain-maintenance"
for unit in corpusbrain-maintenance.service corpusbrain-maintenance.timer; do
    install -Dm644 "$repo/packaging/linux/systemd/$unit" "$prefix/lib/systemd/user/$unit"
done

for file in "$repo"/browser-extension/* "$repo"/hooks/* "$repo"/adapters/README.md \
    "$repo"/adapters/gnome/* "$repo"/adapters/kwin/metadata.json "$repo"/adapters/kwin/contents/code/*; do
    install -Dm644 "$file" "$share/${file#"$repo"/}"
done

install -Dm644 "$repo/desktop/atlas/Z-Anatomy-LICENSE.txt" "$prefix/share/doc/corpusbrain/Z-Anatomy-LICENSE.txt"
install -Dm644 "$repo/desktop/atlas/README.md" "$prefix/share/doc/corpusbrain/atlas.md"
install -Dm644 "$repo/desktop/editor/THIRD_PARTY_LICENSES.txt" "$prefix/share/doc/corpusbrain/CodeMirror-LICENSES.txt"
