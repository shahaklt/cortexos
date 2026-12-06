# Anatomical meshes

The source is [Z-Anatomy](https://github.com/Z-Anatomy/Models-of-human-anatomy) by Gauthier Kervyn and contributors, distributed under [CC BY-SA 4.0](https://creativecommons.org/licenses/by-sa/4.0/). It includes adapted [BodyParts3D](https://lifesciencedb.jp/bp3d/) geometry from the Database Center for Life Science under [CC BY-SA 2.1 Japan](https://creativecommons.org/licenses/by-sa/2.1/jp/). Mesh exports preserve those attributions and use CC BY-SA 4.0 for the adapted atlas.

Run `sh desktop/atlas/export.sh OUTPUT.json` on a development machine with Blender. The script pins the source revision and verifies the archive before opening it with automatic script execution disabled. The export converts Blender coordinates to Qt's Y-up convention and retains triangulated geometry grouped by anatomical region: cortex, deep nuclei (thalamus, hypothalamus, caudate), brainstem (medulla, pons, midbrain), cerebellum, spinal cord (cord, dura, horns) and ganglia (spinal and sympathetic). The skeleton is left out: the view shows the nervous system only. Peripheral and cranial nerves are curves in the source file and are exported as polylines (`{"name", "path": [x, y, z, ...]}`) in the `nerves` group; Bezier segments are sampled at six points each, and vessels or landmarks named after nerves are left out.

## ARM Linux extraction without Blender

Download and verify the pinned archive using the URL and checksum in
`export.sh`. Extract `Z-Anatomy/Startup.blend` with `unzip -p`. In a Python
environment with `blender-asset-tracer==1.23`, run:

```sh
python desktop/atlas/export_sdna.py /path/to/Startup.blend /path/to/atlas.json
desktop/build/cortexos-desktop --check-atlas /path/to/atlas.json
```

This reader targets the pinned Blender 3.05 file. It extracts stored mesh
layers without evaluating modifiers or scripts. It reports unsupported blocks.
A few meshes in the pinned file (pons, midbrain, thalamus) store fewer vertices
than their faces reference: faces past the stored vertices are dropped, and a
shape is kept only when at least 80% of its faces survive. The desktop checker validates the
result's structure. Inspect the visible atlas before shipping it.

The bundle in `cortexos.json` is the export from the pinned archive using
`export_sdna.py` and the documented parser version. Its upstream credits are
retained in `Z-Anatomy-LICENSE.txt`. The Qt desktop loads this bundled copy by
default and accepts a local atlas path as an override.
