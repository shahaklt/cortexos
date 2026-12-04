#!/bin/sh
set -eu

repo=$(CDPATH='' cd -- "$(dirname -- "$0")/../../.." && pwd -P)
manifest="$repo/packaging/linux/flatpak/org.corpusbrain.Desktop.yml"
metainfo="$repo/packaging/linux/flatpak/org.corpusbrain.Desktop.metainfo.xml"

if [ "${1:-}" = "--validate" ]; then
    test -f "$manifest"
    test -f "$metainfo"
    if command -v appstreamcli >/dev/null 2>&1; then
        appstreamcli validate --no-net "$metainfo"
    else
        python3 -c 'import sys, xml.etree.ElementTree as ET; ET.parse(sys.argv[1])' "$metainfo"
    fi
    echo "Validated Flatpak manifest and AppStream metainfo."
    exit 0
fi

if [ "$#" -ne 1 ]; then
    echo "Usage: $0 OUTPUT.flatpak | --validate" >&2
    exit 2
fi

if ! command -v flatpak-builder >/dev/null 2>&1 || ! command -v flatpak >/dev/null 2>&1; then
    echo "Install flatpak and flatpak-builder with org.kde.Platform//6.8, io.qt.qtwebengine.BaseApp//6.8, and org.freedesktop.Sdk.Extension.rust-stable//24.08." >&2
    exit 1
fi

output=$(realpath -m -- "$1")
work=$(mktemp -d)
trap 'rm -rf -- "$work"' EXIT

flatpak-builder --force-clean --repo="$work/repo" "$work/build" "$manifest"
flatpak build-bundle "$work/repo" "$output" org.corpusbrain.Desktop
