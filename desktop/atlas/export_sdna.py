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
    "cord": r"(white matter of spinal cord|spinal cord)",
    "bone": r"(frontal bone|parietal bone|occipital bone|temporal bone|mandible|atlas|axis|sacrum|vertebra [ctl]\d+|\w+ rib|.* of sternum)",
}


def layer(mesh, field, type_id):
    layers = mesh.get_pointer((field, b"layers"))
    for index in range(mesh.get((field, b"totlayer"))):
        if layers.get(b"type", array_index=index) == type_id:
            return mesh.bfile.dereference_pointer(layers.get(b"data", array_index=index))
    raise ValueError(f"Missing custom mesh layer {field!r}/{type_id}")


def extract(source):
    blend = open_cached(source)
    atlas = {group: [] for group in GROUPS}
    for obj in blend.find_blocks_from_code(b"OB"):
        if obj.get(b"type") != 1:
            continue
        name = obj.get((b"id", b"name"), as_str=True)[2:]
        label = re.sub(r"\.[lr]$", "", name, flags=re.I)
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
            co = vertices.get(b"co", array_index=index)
            x, y, z = (sum(matrix[4 * j + axis] * v for j, v in enumerate((*co, 1)))
                       for axis in range(3))
            positions.extend(round(value, 6) for value in (x, z, -y))
        indices = []
        for index in range(polygons.count):
            start = polygons.get(b"loopstart", array_index=index)
            length = polygons.get(b"totloop", array_index=index)
            face = [loops.get(b"v", array_index=i) for i in range(start, start + length)]
            indices.extend(vertex for i in range(1, length - 1)
                           for vertex in (face[0], face[i], face[i + 1]))
        if not indices or min(indices) < 0 or max(indices) >= len(positions) // 3:
            print(f"Skipping {name}: invalid vertex indices", file=sys.stderr)
            continue
        atlas[group].append({"name": name, "positions": positions, "indices": indices})
    missing = [group for group, meshes in atlas.items() if not meshes]
    if missing:
        raise ValueError(f"Missing atlas geometry for {', '.join(missing)}")
    return atlas


if __name__ == "__main__":
    source, destination = map(Path, sys.argv[1:])
    with destination.open("w", encoding="utf-8") as output:
        json.dump(extract(source), output, separators=(",", ":"))
        output.write("\n")
