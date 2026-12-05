"""Copy a seeded record and pad it to N entries spread over its folders, for the 50k benchmark.

Usage: python tools/make-bench-record.py SOURCE.db TARGET.db [N]
Writes generated text only; never touches a personal record.
"""
import hashlib, random, shutil, sqlite3, sys, time

source, target = sys.argv[1], sys.argv[2]
total = int(sys.argv[3]) if len(sys.argv) > 3 else 50_000
shutil.copyfile(source, target)
db = sqlite3.connect(target)
folders = [row[0] for row in db.execute("SELECT id FROM folders")]
have = db.execute("SELECT count(*) FROM entries").fetchone()[0]
rng = random.Random(7)
now = int(time.time())
words = "tide offset sensor housing bowing etude starter crumb league draft literature calibration".split()
with db:
    for index in range(have, total):
        body = " ".join(rng.choice(words) for _ in range(rng.randint(4, 120))) + f" #{index}"
        digest = hashlib.sha256(body.encode()).digest()
        cursor = db.execute(
            "INSERT INTO entries(source, source_ref, kind, tier, occurred_at, content, content_hash) "
            "VALUES ('bench', ?, 'note', 1, ?, ?, ?)",
            (f"bench-{index}", now - rng.randint(0, 86400 * 120), body.encode(), digest))
        if folders and rng.random() < 0.92:
            db.execute("INSERT INTO entry_folders(entry_id, folder_id) VALUES (?, ?)",
                       (cursor.lastrowid, rng.choice(folders)))
print(db.execute("SELECT count(*) FROM entries").fetchone()[0], "entries")
