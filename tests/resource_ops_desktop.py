"""Smoke test the asset report using the same fixture as the native interop test."""
from contextlib import closing
import os
from pathlib import Path
import sqlite3
import subprocess
import sys
import tempfile

sys.dont_write_bytecode = True
from resource_ops_compat import DATA, DOC, KEEP, SAMPLE, SUFFIX, files, seed
import json

with tempfile.TemporaryDirectory() as work:
    root = Path(work)
    workspace = root / "workspace"
    seed(workspace)
    before = files(workspace)
    env = {k: v for k, v in os.environ.items() if not k.startswith("OBOBSANG_TEST_")}
    env.update(XDG_DATA_HOME=str(root / "profile"), XDG_CACHE_HOME=str(root / "cache"),
               XDG_CONFIG_HOME=str(root / "config"), OBOBSANG_PROFILE=str(root / "release-guard"),
               OBOBSANG_TEST_RESOURCE_OPS=str(workspace))
    result = subprocess.run([Path(sys.argv[1]).resolve()], env=env, timeout=90, stdin=subprocess.DEVNULL,
                            stdout=subprocess.PIPE, stderr=subprocess.STDOUT, text=True, errors="replace")
    assert result.returncode == 0 and "desktop smoke passed" in result.stdout, result.stdout
    assert files(workspace) == before
    db, = (root / "profile").glob("*/isolated-smoke/notes.sqlite")
    with closing(sqlite3.connect(db.as_uri() + "?mode=ro", uri=True)) as conn:
        note, rev, raw, original = conn.execute(
            "SELECT id,revision,structure,source FROM notes WHERE source_id=?", (DOC,)).fetchone()
        assert rev == 3 and original.encode() == (workspace / "data" / SAMPLE).read_bytes()
        assert conn.execute("SELECT count(*) FROM history WHERE note=?", (note,)).fetchone() == (2,)
        assert conn.execute("SELECT count(*),sum(generated) FROM asset_promotions").fetchone() == (2, 1)
        assert conn.execute("SELECT count(*) FROM resources WHERE data=?", (DATA,)).fetchone() == (3,)
        row = json.loads(raw)["Children"][0]
        assert [v["TextMarkAHref"] for v in row["Children"] if "TextMarkAHref" in v] == [KEEP + SUFFIX, KEEP]
    print("Rename, cancellation, duplicate reuse, history, retained files and original bytes verified.")
