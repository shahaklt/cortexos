#!/bin/sh
# Rebake desktop/viz/shaders/*.qsb after editing a shader. Needs qsb from Qt Shader Tools.
# The .qsb files are committed so the build does not depend on the Shader Tools module.
set -eu
QSB=${QSB:-qsb}
cd "$(dirname "$0")/../desktop/viz/shaders"
for shader in *.vert *.frag; do
    "$QSB" --glsl "100es,120,150" --hlsl 50 --msl 12 -o "$shader.qsb" "$shader"
done
