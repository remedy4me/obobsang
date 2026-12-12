"""Linux SQL microbenchmark, run with python3 tests/query_benchmark.py.

Separate processes run old and current SQL on identical in-memory synthetic
databases. Temp tables are deliberately in RAM to stress graph fan-in. This
measures SQLite work, not the desktop, Rust JSON parsing or production RSS.
"""
import hashlib
import json
import resource
import sqlite3
import statistics
import subprocess
import sys
import time
from pathlib import Path

SRC = Path(__file__).resolve().parents[1] / "src"
N = 30_000


def sql(file, prefix):
    # Use the queries under test rather than a separately maintained SQL copy.
    source = (SRC / file).read_text(encoding="utf-8")
    start = source.index('"' + prefix) + 1
    return source[start:source.index('"', start)]


def prepare(current):
    db = sqlite3.connect(":memory:")
    db.execute("PRAGMA temp_store=MEMORY")
    for script in ("schema", "links", "workspace", "blocks"):
        db.executescript((SRC / (script + ".sql")).read_text(encoding="utf-8"))
    # Bypass FTS construction, as none of the benchmark cases runs a MATCH.
    db.execute("DROP TRIGGER insert_search")
    if current:
        db.executescript(sql("lib.rs", "CREATE INDEX IF NOT EXISTS recent_notes"))
    db.executemany("INSERT INTO books(id,name) VALUES(?,?)",
                   ((i, str(i)) for i in range(2, 11)))
    db.executemany(
        "INSERT INTO notes(id,book,title,body,updated,structure) VALUES(?,?,?,?,?,?)",
        ((i, 1+i%10, str(i) if i != 1 else "x"*4096, "a"*700, i//50,
          '{"Type":"NodeDocument","Children":[],"Padding":"' + "x"*960 + '"}')
         for i in range(1, N+1)))
    db.executemany("INSERT INTO source_blocks(block,note) VALUES(?,?)",
                   ((f"{i}-{k}", i) for i in range(1, N+1) for k in range(6)))
    db.executemany("INSERT INTO source_refs(note,target) VALUES(?,?)",
                   ((i, f"{1 if i%2 else i-1}-{i%6}") for i in range(1, N+1)))
    db.commit()
    return db


def queries(current):
    recent = sql("lib.rs", "SELECT id,title,substr(body,1,100),updated FROM notes")
    search = sql("search.rs", "SELECT n.id,n.title,b.name,n.structure,CASE")
    graph = (SRC / "adjacent.sql").read_text(encoding="utf-8") + sql("graph.rs", "SELECT root.title,")
    if not current:
        graph = graph.replace("(SELECT count(*) FROM adjacent)", "count(a.other) OVER ()")
    for book in (None, 1):
        suffix = "global" if book is None else "book"
        scope = ("book=?1 AND" if book else "") if current else "(?1 IS NULL OR book=?1) AND"
        query = recent.format(scope=scope, clause=sql("lib.rs", "(?3='' OR instr(lower(title)"))
        yield "recent_" + suffix, query, (book, 0, "", 0)
        scope = ("n.book=?1 AND" if book else "") if current else "(?1 IS NULL OR n.book=?1) AND"
        query = search.format(scope=scope, access="NOT INDEXED" if current and not book else "",
                              condition=sql("search.rs", "(?3='' OR instr(lower(n.title)"))
        yield "block_candidates_" + suffix, query, (book, N, "")
    yield "graph", graph, (1,)


def benchmark(current):
    db = prepare(current)
    output = {}
    for name, query, params in queries(current):
        data = db.execute(query, params).fetchall()
        if name == "graph":
            assert len(data) == 250 and data[0][1] == N//2
        samples = []
        for _ in range(5):
            start = time.perf_counter()
            db.execute(query, params).fetchall()
            samples.append(1000 * (time.perf_counter() - start))
        plan = [r[3] for r in db.execute("EXPLAIN QUERY PLAN " + query, params)]
        output[name] = {
            "ms": round(statistics.median(samples), 3),
            "peak_mib": round(resource.getrusage(resource.RUSAGE_SELF).ru_maxrss / 1024, 1),
            "sort": any("TEMP B-TREE" in step for step in plan),
            "hash": hashlib.sha256(repr(data).encode()).hexdigest(),
        }
    return output


if __name__ == "__main__":
    if len(sys.argv) == 2:
        print(json.dumps(benchmark(sys.argv[1] == "current")))
    else:
        old, new = [json.loads(subprocess.check_output([sys.executable, __file__, mode]))
                    for mode in ("legacy", "current")]
        print(f"SQLite {sqlite3.sqlite_version}, {N} synthetic notes, legacy → current")
        for key, a in old.items():
            b = new[key]
            assert a["hash"] == b["hash"], key
            print(f"{key:26} {a['ms']:8} → {b['ms']:8} ms    "
                  f"temp sort {a['sort']} → {b['sort']}    "
                  f"process peak {a['peak_mib']} → {b['peak_mib']} MiB")
