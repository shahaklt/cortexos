#!/bin/sh
set -eu

stage_only=0
if [ "${1:-}" = "--stage-only" ]; then
    stage_only=1
    shift
fi

if [ "$#" -ne 3 ]; then
    echo "Usage: $0 [--stage-only] OUTPUT_PATH BACKEND_BINARY DESKTOP_BINARY" >&2
    echo "Builds an AppImage (or stages an AppDir with --stage-only)." >&2
    exit 2
fi

repo=$(CDPATH='' cd -- "$(dirname -- "$0")/../../.." && pwd -P)
output=$(realpath -m -- "$1")
backend=$(realpath -- "$2")
desktop=$(realpath -- "$3")

if [ "$stage_only" -eq 1 ]; then
    appdir=$output
    rm -rf -- "$appdir"
    mkdir -p -- "$appdir"
else
    work=$(mktemp -d)
    trap 'rm -rf -- "$work"' EXIT
    appdir=$work/AppDir
fi

"$repo/packaging/linux/stage.sh" "$appdir" "$backend" "$desktop"
install -Dm755 "$repo/packaging/linux/appimage/AppRun" "$appdir/AppRun"
install -Dm644 "$repo/packaging/linux/corpusbrain.desktop" "$appdir/corpusbrain.desktop"
install -Dm644 "$repo/packaging/linux/corpusbrain.svg" "$appdir/corpusbrain.svg"
ln -sf corpusbrain.svg "$appdir/.DirIcon"

# Bundle Qt WebEngine resources and process when qmake6 is present and BUNDLE_QT_WEBENGINE=1.
if [ "${BUNDLE_QT_WEBENGINE:-0}" = "1" ] && command -v qmake6 >/dev/null 2>&1; then
    qt_libexec=$(qmake6 -query QT_INSTALL_LIBEXECS)
    qt_data=$(qmake6 -query QT_INSTALL_DATA)
    qt_translations=$(qmake6 -query QT_INSTALL_TRANSLATIONS)
    if [ -x "$qt_libexec/QtWebEngineProcess" ]; then
        install -Dm755 "$qt_libexec/QtWebEngineProcess" "$appdir/usr/libexec/QtWebEngineProcess"
    fi
    if [ -d "$qt_data/resources" ]; then
        mkdir -p "$appdir/usr/resources"
        cp -a "$qt_data/resources/." "$appdir/usr/resources/"
    fi
    if [ -d "$qt_translations/qtwebengine_locales" ]; then
        mkdir -p "$appdir/usr/translations/qtwebengine_locales"
        cp -a "$qt_translations/qtwebengine_locales/." "$appdir/usr/translations/qtwebengine_locales/"
    fi
fi

# Optionally populate shared libraries and Qt plugins with linuxdeploy when available.
if [ "${RUN_LINUXDEPLOY:-0}" = "1" ]; then
    linuxdeploy_bin=${LINUXDEPLOY:-linuxdeploy}
    "$linuxdeploy_bin" --appdir "$appdir" \
        --executable "$appdir/usr/lib/corpusbrain/corpusbrain-desktop" \
        --desktop-file "$appdir/corpusbrain.desktop" \
        --icon-file "$appdir/corpusbrain.svg" \
        --plugin qt
fi

if [ "$stage_only" -eq 1 ]; then
    exit 0
fi

appimagetool_bin=${APPIMAGETOOL:-appimagetool}
if ! command -v "$appimagetool_bin" >/dev/null 2>&1; then
    echo "Missing appimagetool. Set APPIMAGETOOL or install appimagetool, or pass --stage-only." >&2
    exit 1
fi

arch=$(uname -m)
ARCH="${ARCH:-$arch}" "$appimagetool_bin" "$appdir" "$output"
