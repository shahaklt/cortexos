#!/bin/sh
set -eu

if [ "$#" -ne 1 ]; then
    echo "Usage: sh desktop/atlas/export.sh OUTPUT.json" >&2
    exit 2
fi

revision=eb671c8a711c8140127c841ca9c53aa2b3d967c6
checksum=e029688545627bd0214b269e1063143abb580aad72b2c2445d6d8a9a0d9da736
atlas_script_dir=$(CDPATH='' cd -- "$(dirname -- "$0")" && pwd)
atlas_temp_dir=$(mktemp -d)
trap 'rm -rf -- "$atlas_temp_dir"' EXIT

curl --fail --silent --show-error --location \
    "https://raw.githubusercontent.com/Z-Anatomy/Models-of-human-anatomy/$revision/Z-Anatomy.zip" \
    -o "$atlas_temp_dir/atlas.zip"
printf '%s  %s\n' "$checksum" "$atlas_temp_dir/atlas.zip" | sha256sum --check --status
unzip -p "$atlas_temp_dir/atlas.zip" Z-Anatomy/Startup.blend > "$atlas_temp_dir/Startup.blend"
"${BLENDER:-blender}" --background --factory-startup --disable-autoexec \
    "$atlas_temp_dir/Startup.blend" --python-exit-code 1 --python "$atlas_script_dir/export.py" -- "$1"
