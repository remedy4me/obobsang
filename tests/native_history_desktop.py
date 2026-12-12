"""Exercise the isolated desktop on a synthetic native history directory."""
from contextlib import closing
import os
from pathlib import Path
import sqlite3
import subprocess
import sys
import tempfile

from history_compat import BOX, DOC, ORPHAN, OLD, document, files, seed

with tempfile.TemporaryDirectory() as work:
    root = Path(work)
    workspace = root / "workspace"
    seed(workspace, False)
    for key, op in [(DOC, "update"), (ORPHAN, "delete")]:
        folder = workspace / "history" / ("2026-04-12-130000-" + op) / BOX
        folder.mkdir(parents=True)
        (folder / (key + ".sy")).write_text(document(key, OLD[key]))
    before = files(workspace)
    env = {k: v for k, v in os.environ.items() if not k.startswith("OBOBSANG_TEST_")}
    env.update(XDG_DATA_HOME=str(root / "profile"), XDG_CACHE_HOME=str(root / "cache"),
               XDG_CONFIG_HOME=str(root / "config"), OBOBSANG_PROFILE=str(root / "release-guard"),
               OBOBSANG_TEST_NATIVE_HISTORY=str(workspace))
    result = subprocess.run([Path(sys.argv[1]).resolve()], env=env, timeout=90, stdin=subprocess.DEVNULL,
                            stdout=subprocess.PIPE, stderr=subprocess.STDOUT, text=True, errors="replace")
    assert result.returncode == 0 and "desktop smoke passed" in result.stdout, result.stdout
    assert before == files(workspace)
    db, = (root / "profile").glob("*/isolated-smoke/notes.sqlite")
    with closing(sqlite3.connect(db.as_uri() + "?mode=ro", uri=True)) as conn:
        assert conn.execute("SELECT count(*) FROM native_history").fetchone() == (2,)
        notes = conn.execute("SELECT source_id,body,source_path FROM notes ORDER BY source_id").fetchall()
        assert [(key, text.strip()) for key, text, _ in notes] == list(OLD.items()), notes
        assert notes[1][2] is None and notes[0][2]
        history = conn.execute("SELECT body FROM history ORDER BY revision").fetchall()
        assert [text.strip() for text, in history] == ["current text", "live edit"], history
    print("Native history import, live draft, cancel, restore, recovery and original files verified.")
