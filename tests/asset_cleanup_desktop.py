"""Smoke test the asset report using the same fixture as the native interop test."""
from contextlib import closing
import os
from pathlib import Path
import sqlite3
import subprocess
import sys
import tempfile

from asset_cleanup_compat import UNUSED, files, seed

with tempfile.TemporaryDirectory() as work:
    root = Path(work)
    workspace = root / "workspace"
    seed(workspace)
    before = files(workspace)
    env = {k: v for k, v in os.environ.items() if not k.startswith("OBOBSANG_TEST_")}
    env.update(XDG_DATA_HOME=str(root / "profile"), XDG_CACHE_HOME=str(root / "cache"),
               XDG_CONFIG_HOME=str(root / "config"), OBOBSANG_PROFILE=str(root / "release-guard"),
               OBOBSANG_TEST_ASSET_CLEAN=str(workspace))
    result = subprocess.run([Path(sys.argv[1]).resolve()], env=env, timeout=90, stdin=subprocess.DEVNULL,
                            stdout=subprocess.PIPE, stderr=subprocess.STDOUT, text=True, errors="replace")
    assert result.returncode == 0 and "desktop smoke passed" in result.stdout, result.stdout
    assert files(workspace) == before
    db, = (root / "profile").glob("*/isolated-smoke/notes.sqlite")
    with closing(sqlite3.connect(db.as_uri() + "?mode=ro", uri=True)) as conn:
        rows = conn.execute("SELECT r.path,r.data,q.hidden,q.version FROM asset_quarantine q "
                            "JOIN resources r ON r.id=q.asset").fetchall()
        assert rows == [(UNUSED, b"unused content", 0, 2)], rows
    print("Asset cleanup UI, cancel, restore, block navigation and original bytes verified.")
