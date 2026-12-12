"""Run the desktop smoke binary with an isolated copy fixture."""
from contextlib import closing
import json
import os
from pathlib import Path
import sqlite3
import subprocess
import sys
import tempfile

from duplicate_compat import seed, files, C


with tempfile.TemporaryDirectory() as work:
    root = Path(work)
    source = root / "source"
    seed(source)
    original = files(source)
    env = {k:v for k,v in os.environ.items() if not k.startswith("OBOBSANG_TEST_")}
    env.update(XDG_DATA_HOME=str(root / "data"), XDG_CONFIG_HOME=str(root / "config"),
               XDG_CACHE_HOME=str(root / "cache"), OBOBSANG_PROFILE=str(root / "release-guard"),
               OBOBSANG_TEST_DUPLICATE=str(source))
    result = subprocess.run([Path(sys.argv[1]).resolve()], env=env, timeout=90, stdin=subprocess.DEVNULL,
                            stdout=subprocess.PIPE, stderr=subprocess.STDOUT, text=True, errors="replace")
    assert result.returncode == 0 and "desktop smoke passed" in result.stdout, result.stdout
    db, = (root / "data").glob("*/isolated-smoke/notes.sqlite")
    assert files(source)==original
    with closing(sqlite3.connect(db.as_uri()+"?mode=ro",uri=True)) as conn:
        rows = conn.execute("SELECT id,parent,structure FROM notes WHERE source IS NULL ORDER BY id").fetchall()
        single, tree, sub = rows
        assert single[1] is None and tree[1] is None and sub[1]==tree[0]
        def para(row):
            return json.loads(row[2])["Children"][0]
        def target(row):
            return para(row)["Children"][1]["TextMarkBlockRefID"]
        assert target(single)==C and target(tree)==para(sub)["ID"] and target(sub)==para(tree)["ID"]
        assert conn.execute("SELECT count(*) FROM history").fetchone()==(0,)
    print("Copy dialog cancellation, single document, subtree and link targets verified.")
