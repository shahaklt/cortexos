"""Read the pinned Blender 3.05 archive without running Blender or its scripts."""

import json
import re
import sys
from pathlib import Path

from blender_asset_tracer.blendfile import open_cached

GROUPS = {
    "cortex": r".*(gyrus|gyri|cuneus|precuneus|parietal lobule).*",
    "brainstem": r"(medulla oblongata|pons|midbrain)",
    "cerebellum": r"(.*cerebellum.*|.*semilunar lobule.*)",
    "deep": r"(thalamus|hypothalamus|caudate nucleus)",
    "cord": r"(white matter of spinal cord|spinal cord|spinal dura|(anterior|posterior) horn of spinal cord)",
    "ganglia": r"(spinal ganglion|ganglia of sympathetic trunk|.* ganglion)",
    "bone": r"(frontal bone|parietal bone|occipital bone|temporal bone|mandible|atlas|axis|sacrum|vertebra [ctl]\d+|\w+ rib|.* of sternum)",
}

# Peripheral and cranial nerves are curves in the source file: they are kept as polylines
# ("path"), not triangles. Vessels, nodes and bony landmarks named after nerves are not nerves.
NERVES = r".*(nerve|plexus|rami|ramus|root of|trunk of|cord of brachial|cauda equina|ansa|nervus).*"
NOT_NERVES = r".*(artery|arteries|vein|venous|node|ligament|muscle|tendon|groove|foramen|notch|sulcus|canal|fissure|nucleus).*"
# Bezier segments are sampled at this many points each.
STEPS = 6


def layer(mesh, field, type_id):
    layers = mesh.get_pointer((field, b"layers"))
    for index in range(mesh.get((field, b"totlayer"))):
        if layers.get(b"type", array_index=index) == type_id:
            return mesh.bfile.dereference_pointer(layers.get(b"data", array_index=index))
    raise ValueError(f"Missing custom mesh layer {field!r}/{type_id}")


def world(matrix, point):
    """Blender local to world, then Blender Z-up to Qt Y-up."""
    x, y, z = (sum(matrix[4 * j + axis] * v for j, v in enumerate((*point, 1))) for axis in range(3))
    return round(x, 6), round(z, 6), round(-y, 6)


def bezier(p0, h0, h1, p1, t):
    u = 1 - t
    return tuple(u * u * u * a + 3 * u * u * t * b + 3 * u * t * t * c + t * t * t * d
                 for a, b, c, d in zip(p0, h0, h1, p1))


def curve_paths(obj):
    """Each spline of a curve object as a list of world points."""
    curve = obj.get_pointer(b"data")
    if curve is None:
        return []
    matrix = obj.get(b"obmat")
    paths = []
    spline = curve.get_pointer((b"nurb", b"first"))
    while spline is not None:
        count = spline.get(b"pntsu")
        points = []
        if spline.get(b"type") == 1 and count >= 2:
            triples = spline.get_pointer(b"bezt")
            knots = [triples.get(b"vec", array_index=i) for i in range(count)]
            for a, b in zip(knots, knots[1:]):
                p0, h0, h1, p1 = a[3:6], a[6:9], b[0:3], b[3:6]
                points.extend(bezier(p0, h0, h1, p1, step / STEPS) for step in range(STEPS))
            points.append(tuple(knots[-1][3:6]))
        elif count >= 2:
            controls = spline.get_pointer(b"bp")
            points = [tuple(controls.get(b"vec", array_index=i)[:3]) for i in range(count)]
        if len(points) >= 2:
            paths.append([value for point in points for value in world(matrix, point)])
        spline = spline.get_pointer(b"next")
    return paths


def extract(source):
    blend = open_cached(source)
    atlas = {group: [] for group in GROUPS}
    atlas["nerves"] = []
    for obj in blend.find_blocks_from_code(b"OB"):
        name = obj.get((b"id", b"name"), as_str=True)[2:]
        label = re.sub(r"\.[lr]$", "", name, flags=re.I)
        if obj.get(b"type") == 2:
            if re.fullmatch(NERVES, label, re.I) and not re.fullmatch(NOT_NERVES, label, re.I):
                atlas["nerves"].extend({"name": name, "path": path} for path in curve_paths(obj))
            continue
        if obj.get(b"type") != 1:
            continue
        group = next((key for key, rule in GROUPS.items() if re.fullmatch(rule, label, re.I)), None)
        if group is None:
            continue
        mesh = obj.get_pointer(b"data")
        if mesh is None or not mesh.get(b"totpoly"):
            continue
        matrix = obj.get(b"obmat")
        vertices = layer(mesh, b"vdata", 0)
        polygons = layer(mesh, b"pdata", 25)
        loops = layer(mesh, b"ldata", 26)
        if (vertices.dna_type.dna_type_id, polygons.dna_type.dna_type_id, loops.dna_type.dna_type_id) != (b"MVert", b"MPoly", b"MLoop"):
            print(f"Skipping {name}: unsupported mesh blocks", file=sys.stderr)
            continue
        positions = []
        for index in range(vertices.count):
            positions.extend(world(matrix, vertices.get(b"co", array_index=index)))
        indices = []
        for index in range(polygons.count):
            start = polygons.get(b"loopstart", array_index=index)
            length = polygons.get(b"totloop", array_index=index)
            face = [loops.get(b"v", array_index=i) for i in range(start, start + length)]
            indices.extend(vertex for i in range(1, length - 1)
                           for vertex in (face[0], face[i], face[i + 1]))
        # A few meshes in the pinned file (pons, midbrain, thalamus) store fewer vertices than
        # their faces reference. Faces that reach past the stored vertices are dropped; the mesh
        # is kept when at least 80% of its faces survive.
        count = len(positions) // 3
        kept = [i for i in range(0, len(indices), 3) if all(0 <= v < count for v in indices[i:i + 3])]
        if not kept or len(kept) * 3 < 0.8 * len(indices):
            print(f"Skipping {name}: invalid vertex indices", file=sys.stderr)
            continue
        if len(kept) * 3 < len(indices):
            print(f"Trimmed {name}: kept {len(kept)} of {len(indices) // 3} faces", file=sys.stderr)
        indices = [v for i in kept for v in indices[i:i + 3]]
        atlas[group].append({"name": name, "positions": positions, "indices": indices})
    missing = [group for group, meshes in atlas.items() if not meshes]
    if missing:
        raise ValueError(f"Missing atlas geometry for {', '.join(missing)}")
    return atlas


if __name__ == "__main__":
    source, destination = map(Path, sys.argv[1:])
    # Keeps the bundle small: six decimals are already finer than the source's precision.
    with destination.open("w", encoding="utf-8") as output:
        json.dump(extract(source), output, separators=(",", ":"))
        output.write("\n")
