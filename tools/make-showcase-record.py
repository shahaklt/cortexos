"""Copy a seeded demo record and grow it into a multi-year showcase for screenshots and video.

Usage: python tools/make-showcase-record.py SOURCE.db TARGET.db [N]

Adds N generated entries (default 24,000) over four years, in ten folders whose activity rises
and falls, from several sources and kinds, at human hours of the day. Generated text only; it
never touches a personal record.
"""
import hashlib
import math
import random
import shutil
import sqlite3
import sys
import time

source, target = sys.argv[1], sys.argv[2]
total = int(sys.argv[3]) if len(sys.argv) > 3 else 24_000
shutil.copyfile(source, target)
db = sqlite3.connect(target)
rng = random.Random(11)

end = int(time.time())
start = end - 4 * 365 * 86400
# Each folder has a few bursts of attention: (centre as a fraction of the span, width, weight).
topics = {
    "Medical school": [(0.15, 0.12, 3.0), (0.55, 0.18, 2.0)],
    "Research papers": [(0.35, 0.2, 2.0), (0.8, 0.1, 1.6)],
    "Business": [(0.7, 0.15, 2.5), (0.95, 0.05, 2.0)],
    "Writing": [(0.25, 0.3, 1.0), (0.9, 0.08, 1.4)],
    "Money": [(0.45, 0.4, 0.7)],
    "Building": [(0.6, 0.1, 1.8), (0.85, 0.12, 2.2)],
    "Home": [(0.5, 0.5, 0.5)],
    "Reading group": [(0.1, 0.06, 1.2), (0.65, 0.05, 1.0)],
    "Running": [(0.3, 0.08, 1.0), (0.75, 0.2, 0.8)],
    "Inbox": [(0.98, 0.03, 3.0)],
}
sources = [("notes", 5), ("chatgpt", 4), ("claude-code", 3), ("import", 3), ("email", 2), ("browser", 1)]
kinds = {"notes": ["note", "idea", "question", "decision"], "chatgpt": ["conversation"], "claude-code": ["conversation", "session"],
         "import": ["document"], "email": ["email"], "browser": ["page"]}
words = ("tide offset sensor housing etude starter crumb league draft literature calibration pulmonary renal "
         "budget invoice prototype launch chapter outline interval estimate trial cohort tempo mileage").split()

folder_ids = {}
with db:
    for name in topics:
        row = db.execute("SELECT id FROM folders WHERE name = ?", (name,)).fetchone()
        folder_ids[name] = row[0] if row else db.execute("INSERT INTO folders(name) VALUES (?)", (name,)).lastrowid


def weighted(pairs):
    total_weight = sum(w for _, w in pairs)
    pick = rng.random() * total_weight
    for value, weight in pairs:
        pick -= weight
        if pick <= 0:
            return value
    return pairs[-1][0]


def moment(bursts):
    centre, width, _ = weighted([(b, b[2]) for b in bursts])
    fraction = min(0.999, max(0.0, rng.gauss(centre, width / 2)))
    day = start + int(fraction * (end - start))
    day -= day % 86400
    # Mornings and late evenings, fewer at night; weekends lighter.
    hour = weighted([(h, 0.2 if h < 7 else 2.5 if 9 <= h <= 12 else 1.2 if h < 18 else 2.0 if h <= 23 else 0.5) for h in range(24)])
    stamp = day + hour * 3600 + rng.randint(0, 3599)
    if time.gmtime(stamp).tm_wday >= 5 and rng.random() < 0.45:
        stamp -= 2 * 86400
    return max(start, min(end - 60, stamp))


folder_weights = [(name, sum(b[2] * b[1] for b in bursts)) for name, bursts in topics.items()]
with db:
    for index in range(total):
        name = weighted(folder_weights)
        occurred = moment(topics[name])
        src = weighted(sources)
        kind = rng.choice(kinds[src])
        body = f"{name}: " + " ".join(rng.choice(words) for _ in range(int(rng.lognormvariate(3.5, 1.0)) + 3)) + f" #{index}"
        digest = hashlib.sha256(body.encode()).digest()
        cursor = db.execute(
            "INSERT INTO entries(source, source_ref, kind, tier, occurred_at, ingested_at, content, content_hash) "
            "VALUES (?, ?, ?, 1, ?, ?, ?, ?)",
            (src, f"showcase-{index}", kind, occurred, occurred + rng.randint(0, 86400 * 30), body.encode(), digest))
        if name != "Inbox" and rng.random() < 0.94:
            db.execute("INSERT INTO entry_folders(entry_id, folder_id) VALUES (?, ?)", (cursor.lastrowid, folder_ids[name]))
print(db.execute("SELECT count(*) FROM entries").fetchone()[0], "entries")
