"""Register a new viz unit in the .pro VIZ list and vizregistry.cpp.

Usage: python tools/add-viz.py fooviz FooViz
"""
import pathlib
import re
import sys

BACKSLASH = chr(92)
NEWLINE = chr(10)

unit, cls = sys.argv[1], sys.argv[2]
root = pathlib.Path(__file__).resolve().parent.parent / "desktop"

pro = root / "corpusbrain-desktop.pro"
text = pro.read_text().replace(chr(13), "")
match = re.search(r"VIZ = (.*?)" + NEWLINE + r"for\(", text, re.S)
raw = match.group(1).replace(BACKSLASH + "n", " ").replace(BACKSLASH, " ")
units = [u for u in raw.split() if u != "n"]
if unit not in units:
    units.append(unit)
body = "VIZ = " + (" " + BACKSLASH + NEWLINE + "    ").join(units) + NEWLINE
text = text[:match.start()] + body + text[match.end() - len("for("):]
pro.write_text(text)

reg = root / "viz" / "vizregistry.cpp"
text = reg.read_text().replace(chr(13), "")
include = f'#include "{unit}.h"' + NEWLINE
if include not in text:
    text = text.replace('#include "vizcanvas.h"' + NEWLINE, include + '#include "vizcanvas.h"' + NEWLINE, 1)
line = f'    qmlRegisterType<{cls}>(module, 1, 0, "{cls}");' + NEWLINE
if line not in text:
    anchor = '    qmlRegisterSingletonInstance(module, 1, 0, "Palettes"'
    text = text.replace(anchor, line + anchor, 1)
reg.write_text(text)
