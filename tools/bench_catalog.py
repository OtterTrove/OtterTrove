"""Compare catalog lookups with and without their indexes on the same SQLite data.

    python tools/bench_catalog.py --media 4000 --samples 3

Reads repository SQL only. No network, database files, credentials or media paths.
"""

import argparse
import json
import re
import sqlite3
from pathlib import Path
from statistics import median
from time import perf_counter

ROOT = Path(__file__).resolve().parents[1]
parser = argparse.ArgumentParser()
parser.add_argument("--media", type=int, default=4000)
parser.add_argument("--samples", type=int, default=3)
args = parser.parse_args()
if min(args.media, args.samples) < 1:
    parser.error("media and samples must be positive")
db = sqlite3.connect(":memory:")
db.executescript((ROOT / "engine/src/db/schema.sql").read_text(encoding="utf-8"))
index_names = ("files_media_presence", "plans_media_status", "jobs_recent")
index_sql = []
for name in index_names:
    (definition,) = db.execute(
        "SELECT sql FROM sqlite_schema WHERE type='index' AND name=?", (name,)
    ).fetchone()
    index_sql.append(definition)
    db.execute(f"DROP INDEX {name}")
db.execute("INSERT INTO libraries(id,name,root) VALUES('s','fixture','/in')")
for i in range(args.media):
    key = str(i)
    db.execute(
        "INSERT INTO media(id,identifier,group_key,library_id,metadata) VALUES(?,?,?,'s',?)",
        (key, "DEMO-" + key, key, '{"title":"Example"}'),
    )
    db.execute(
        "INSERT INTO files(id,path,media_id,size,modified,kind,presence) VALUES(?,?,?,100,'0','video',?)",
        (key, "/fixture/" + key, key, "missing" if i % 19 == 0 else "present"),
    )
    if i % 5 == 0:
        db.execute(
            "INSERT INTO plans(id,media_id,media_revision,config_revision,status,value) VALUES(?,?,1,1,'completed','{}')",
            (key, key),
        )
phase = re.search(
    r'const PHASE: &str = "([^"]+)";',
    (ROOT / "engine/src/catalog.rs").read_text(encoding="utf-8"),
)[1]
query = f"SELECT {phase} AS phase,count(*) FROM media m GROUP BY phase"


def measure():
    result = db.execute(query).fetchall()
    times = []
    for _ in range(args.samples):
        start = perf_counter()
        assert db.execute(query).fetchall() == result
        times.append((perf_counter() - start) * 1000)
    return result, round(median(times), 2)


before, old = measure()
for definition in index_sql:
    db.execute(definition)
after, new = measure()
assert before == after
print(
    json.dumps(
        dict(
            media=args.media,
            sqlite=sqlite3.sqlite_version,
            samples=args.samples,
            old_ms=old,
            new_ms=new,
            speedup=round(old / max(0.001, new), 1),
            counts=after,
        )
    )
)
