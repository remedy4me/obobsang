"""Run a synthetic event plugin with a private --features smoke profile."""

import json
import os
from pathlib import Path
import sqlite3
import subprocess
import sys
import tempfile


def exercise(binary, root):
    plugin = Path(__file__).resolve().parents[1] / "examples/event-plugin"
    env = dict(os.environ, XDG_DATA_HOME=str(root / "profile"), XDG_CACHE_HOME=str(root / "cache"),
               XDG_CONFIG_HOME=str(root / "config"), OBOBSANG_PROFILE=str(root / "release-guard"),
               OBOBSANG_TEST_PLUGIN_EVENTS=str(plugin))
    result = subprocess.run([binary], env=env, timeout=70, stdout=subprocess.PIPE,
                            stderr=subprocess.STDOUT, text=True)
    if result.returncode or "desktop smoke passed" not in result.stdout:
        raise RuntimeError(result.stdout)
    db, = (root / "profile").glob("*/isolated-smoke/notes.sqlite")
    with sqlite3.connect(db.as_uri() + "?mode=ro", uri=True) as conn:
        assert conn.execute("SELECT keys,bytes FROM plugin_storage").fetchall() == [(0, 0)]
        body, structure, rev = conn.execute(
            "SELECT body,structure,revision FROM notes WHERE title='Plain event'").fetchone()
        assert body == "前😀ABC 后" and structure is None and rev == 3, (body, structure, rev)
        raw, rev = conn.execute("SELECT structure,revision FROM notes WHERE title='Rich event'").fetchone()
        marks = json.loads(raw)["Children"][0]["Children"]
        assert marks[0]["TextMarkType"] == "strong" and marks[0]["TextMarkTextContent"] == "【待核对】A &amp; B"
        assert len(marks) == 1 and rev == 4
    conn.close()
    print("Plugin event menus, preview, cancellation, apply, history and style tests passed.")


if __name__ == "__main__":
    with tempfile.TemporaryDirectory(prefix="obobsang-events-") as tmp:
        exercise(Path(sys.argv[1]).resolve(strict=True), Path(tmp))
