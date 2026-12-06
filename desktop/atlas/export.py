"""Export selected Z-Anatomy structures as a compact atlas: triangle meshes, plus the
peripheral and cranial nerves as polylines ("path")."""

import json
import re
import sys
from pathlib import Path

import bpy
from mathutils.geometry import interpolate_bezier

GROUPS = {
    "cortex": re.compile(r"(cerebral hemisphere|frontal lobe|parietal lobe|temporal lobe|occipital lobe)", re.I),
    "brainstem": re.compile(r"(brainstem|midbrain|pons|medulla oblongata)", re.I),
    "cerebellum": re.compile(r"cerebellum", re.I),
    "deep": re.compile(r"(thalamus|hypothalamus|caudate nucleus)", re.I),
    "cord": re.compile(r"(spinal cord|white matter of spinal cord|spinal dura|(anterior|posterior) horn of spinal cord)", re.I),
    "ganglia": re.compile(r"(spinal ganglion|ganglia of sympathetic trunk|.* ganglion)", re.I),
    "bone": re.compile(r"(skull|frontal bone|parietal bone|occipital bone|temporal bone|vertebral column|rib|sternum)", re.I),
}


# Same rules as export_sdna.py: nerves are curves; vessels and landmarks named after them are not.
NERVES = re.compile(r".*(nerve|plexus|rami|ramus|root of|trunk of|cord of brachial|cauda equina|ansa|nervus).*", re.I)
NOT_NERVES = re.compile(r".*(artery|arteries|vein|venous|node|ligament|muscle|tendon|groove|foramen|notch|sulcus|canal|fissure|nucleus).*", re.I)
STEPS = 6


def world(matrix, point):
    x, y, z = matrix @ point
    return [round(value, 6) for value in (x, z, -y)]


def nerve_paths(object_):
    matrix = object_.matrix_world
    paths = []
    for spline in object_.data.splines:
        if spline.type == "BEZIER" and len(spline.bezier_points) >= 2:
            knots = spline.bezier_points
            points = []
            for a, b in zip(knots, knots[1:]):
                points.extend(interpolate_bezier(a.co, a.handle_right, b.handle_left, b.co, STEPS + 1)[:-1])
            points.append(knots[-1].co)
        else:
            points = [point.co.xyz for point in spline.points]
        if len(points) >= 2:
            paths.append({"name": object_.name, "path": [value for point in points for value in world(matrix, point)]})
    return paths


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
    atlas["nerves"] = []
    for object_ in sorted(bpy.data.objects, key=lambda item: item.name):
        label = re.sub(r"(?:\.[a-z]|\.\d{3})+$", "", object_.name)
        if object_.type == "CURVE":
            if NERVES.fullmatch(label) and not NOT_NERVES.fullmatch(label):
                atlas["nerves"].extend(nerve_paths(object_))
            continue
        group = group_for(object_.name)
        if group and object_.type == "MESH" and len(object_.data.polygons):
            atlas[group].append(structure(object_))
    if not atlas["cortex"]:
        raise RuntimeError("The atlas lacked an exportable cortical mesh")
    output.write_text(json.dumps(atlas, separators=(",", ":")) + "\n", encoding="utf-8")


if __name__ == "__main__":
    main()
