#!/bin/sh
set -eu

if [ "$#" -ne 3 ]; then
    echo "Usage: $0 OUTPUT.rpm BACKEND_BINARY DESKTOP_BINARY" >&2
    echo "Build both binaries on the target Fedora release before packaging." >&2
    exit 2
fi

repo=$(CDPATH='' cd -- "$(dirname -- "$0")/../../.." && pwd -P)
output=$(realpath -m -- "$1")
work=$(mktemp -d)
trap 'rm -rf -- "$work"' EXIT
"$repo/packaging/linux/stage.sh" "$work/package" "$2" "$3"
mkdir -p "$work/SOURCES"
tar -cf "$work/SOURCES/corpusbrain-staged.tar" -C "$work/package" usr

version=$(sed -n 's/^version = "\([^"]*\)"/\1/p' "$repo/Cargo.toml" | head -n 1)
rpmbuild -bb --define "_topdir $work" --define "corpusbrain_version $version" \
    "$repo/packaging/linux/rpm/corpusbrain.spec"
set -- "$work"/RPMS/*/corpusbrain-"$version"-*.rpm
if [ "$#" -ne 1 ] || [ ! -f "$1" ]; then
    echo "Expected exactly one corpusbrain RPM" >&2
    exit 1
fi
cp -- "$1" "$output"
