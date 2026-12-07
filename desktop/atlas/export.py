"""Export selected Z-Anatomy structures as a compact atlas of triangle meshes."""

import json
import re
import sys
from pathlib import Path

import bpy

GROUPS = {
    "cortex": re.compile(r"(cerebral hemisphere|frontal lobe|parietal lobe|temporal lobe|occipital lobe)", re.I),
    "brainstem": re.compile(r"(brainstem|midbrain|pons|medulla oblongata)", re.I),
    "cerebellum": re.compile(r"cerebellum", re.I),
    "deep": re.compile(r"(thalamus|hypothalamus|caudate nucleus)", re.I),
    "cord": re.compile(r"(spinal cord|white matter of spinal cord|spinal dura|(anterior|posterior) horn of spinal cord)", re.I),
}


def group_for(name):
    name = re.sub(r"(?:\.[a-z]|\.\d{3})+$", "", name)
    return next((group for group, pattern in GROUPS.items() if pattern.fullmatch(name)), None)


def structure(object_):
    mesh = object_.data
    mesh.calc_loop_triangles()
    matrix = object_.matrix_world
    vertices = []
    for vertex in mesh.vertices:
        x, y, z = matrix @ vertex.co
        vertices.extend(round(value, 6) for value in (x, z, -y))
    indices = [index for face in mesh.loop_triangles for index in face.vertices]
    return {"name": object_.name, "positions": vertices, "indices": indices}


def main():
    output = Path(sys.argv[sys.argv.index("--") + 1])
    atlas = {group: [] for group in GROUPS}
    for object_ in sorted(bpy.data.objects, key=lambda item: item.name):
        group = group_for(object_.name)
        if group and object_.type == "MESH" and len(object_.data.polygons):
            atlas[group].append(structure(object_))
    if not atlas["cortex"]:
        raise RuntimeError("The atlas lacked an exportable cortical mesh")
    output.write_text(json.dumps(atlas, separators=(",", ":")) + "\n", encoding="utf-8")


if __name__ == "__main__":
    main()
