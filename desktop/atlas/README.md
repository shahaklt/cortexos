# Anatomical meshes

The source is [Z-Anatomy](https://github.com/Z-Anatomy/Models-of-human-anatomy) by Gauthier Kervyn and contributors, distributed under [CC BY-SA 4.0](https://creativecommons.org/licenses/by-sa/4.0/). It includes adapted [BodyParts3D](https://lifesciencedb.jp/bp3d/) geometry from the Database Center for Life Science under [CC BY-SA 2.1 Japan](https://creativecommons.org/licenses/by-sa/2.1/jp/). Mesh exports preserve those attributions and use CC BY-SA 4.0 for the adapted atlas.

Run `sh desktop/atlas/export.sh OUTPUT.json` on a development machine with Blender. The script pins the source revision and verifies the archive before opening it with automatic script execution disabled. The export converts Blender coordinates to Qt's Y-up convention and retains triangulated geometry grouped by anatomical region.
