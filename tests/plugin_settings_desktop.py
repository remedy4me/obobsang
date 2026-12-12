"""Run a synthetic settings plugin with a private --features smoke profile."""

import json
import os
from pathlib import Path
import sqlite3
import subprocess
import sys
import tempfile


def exercise(binary, root):
    plugin = Path(__file__).resolve().parents[1] / "examples/settings-plugin"
    env = dict({k:v for k,v in os.environ.items() if not k.startswith("OBOBSANG_TEST_")}, XDG_DATA_HOME=str(root / "profile"), XDG_CACHE_HOME=str(root / "cache"),
               XDG_CONFIG_HOME=str(root / "config"), OBOBSANG_PROFILE=str(root / "release-guard"),
               OBOBSANG_TEST_SETTINGS=str(plugin))
    result = subprocess.run([binary], env=env, timeout=70, stdout=subprocess.PIPE,
                            stderr=subprocess.STDOUT, text=True)
    if result.returncode or "desktop smoke passed" not in result.stdout:
        raise RuntimeError(result.stdout)
    db, = (root / "profile").glob("*/isolated-smoke/notes.sqlite")
    with sqlite3.connect(db.as_uri() + "?mode=ro", uri=True) as conn:
        raw, = conn.execute("SELECT files FROM plugin_storage WHERE name='obobsang-settings'").fetchone()
        files = json.loads(raw)
        assert list(files) == ["prefs.json"]
        assert json.loads(files["prefs.json"]) == {
            "who": "<b>A</b>", "emoji": True, "tone": "welcome", "note": "甲\n乙"}
    conn.close()
    print("Desktop plugin settings, cancellation, save, reload and inert text passed.")


if __name__ == "__main__":
    with tempfile.TemporaryDirectory(prefix="obobsang-settings-") as tmp:
        exercise(Path(sys.argv[1]).resolve(strict=True), Path(tmp))
