"""Validate desktop/palettes/*.json: twelve stops, shared roles, adjacent hues >= 18 degrees apart.

Mono is exempt from the hue rule and must instead step lightness monotonically.
"""
import colorsys, json, pathlib, sys

ROLES = ["red", "coral", "orange", "yellow", "mint", "mintgreen",
         "teal", "blue", "navy", "violet", "pink", "magenta"]


def hls(hex_value):
    r, g, b = (int(hex_value[i:i + 2], 16) / 255 for i in (1, 3, 5))
    h, l, s = colorsys.rgb_to_hls(r, g, b)
    return h * 360, l, s


def check(path):
    data = json.loads(path.read_text(encoding="utf-8"))
    errors = []
    if data.get("roles") != ROLES:
        errors.append("roles must be " + ", ".join(ROLES))
    stops = data.get("stops", [])
    if len(stops) != 12:
        errors.append(f"expected 12 stops, found {len(stops)}")
        return errors
    if data.get("name") == "Mono":
        lights = [hls(s)[1] for s in stops]
        if any(b <= a for a, b in zip(lights, lights[1:])):
            errors.append("Mono lightness must rise stop by stop")
        return errors
    for i in range(12):
        a, b = hls(stops[i])[0], hls(stops[(i + 1) % 12])[0]
        gap = min(abs(a - b), 360 - abs(a - b))
        if gap < 18:
            errors.append(f"{ROLES[i]}->{ROLES[(i + 1) % 12]} only {gap:.1f} degrees apart")
    return errors


if __name__ == "__main__":
    root = pathlib.Path(sys.argv[1] if len(sys.argv) > 1 else "desktop/palettes")
    failed = False
    for path in sorted(root.glob("*.json")):
        problems = check(path)
        failed |= bool(problems)
        print(f"{path.name}: {'ok' if not problems else '; '.join(problems)}")
    sys.exit(1 if failed else 0)
