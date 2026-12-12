"""Run against the smoke binary with a disposable profile and verify persisted state."""
from contextlib import closing
import os
from pathlib import Path
import sqlite3
import subprocess
import sys
import tempfile

with tempfile.TemporaryDirectory() as work:
    root = Path(work)
    env = {k: v for k, v in os.environ.items() if not k.startswith("OBOBSANG_TEST_")}
    env.update(XDG_DATA_HOME=str(root / "data"), XDG_CACHE_HOME=str(root / "cache"),
               XDG_CONFIG_HOME=str(root / "config"), OBOBSANG_PROFILE=str(root / "release-guard"),
               OBOBSANG_TEST_BOOK_STATE="1")
    result = subprocess.run([Path(sys.argv[1]).resolve()], env=env, timeout=90, stdin=subprocess.DEVNULL,
                            stdout=subprocess.PIPE, stderr=subprocess.STDOUT, text=True, errors="replace")
    assert result.returncode == 0 and "desktop smoke passed" in result.stdout, result.stdout
    db, = (root / "data").glob("*/isolated-smoke/notes.sqlite")
    with closing(sqlite3.connect(db.as_uri() + "?mode=ro", uri=True)) as conn:
        books = conn.execute("SELECT book,sort,closed,pinned,trashed FROM book_flags ORDER BY book").fetchall()
        notes = conn.execute("SELECT title,body,book,trash FROM notes").fetchall()
        assert books == [(1, 2, 0, 1, 0), (2, 1, 0, 0, 1)], books
        assert notes == [("笔记本管理回归", "草稿 📝", 1, 0)], notes
    print("Desktop notebook close, restore, reorder, pin, stale dialog and saved notes verified.")
