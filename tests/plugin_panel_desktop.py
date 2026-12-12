"""Exercise the opt-in toolbar twice in the same temporary smoke profile."""
import json
import os
from pathlib import Path
import sqlite3
import subprocess
import sys
import tempfile


def exercise(binary, root):
    fixture = Path(__file__).resolve().parents[1] / "examples/panel-plugin"
    env = {k: v for k, v in os.environ.items() if not k.startswith("OBOBSANG_TEST_")}
    env.update(XDG_DATA_HOME=str(root / "profile"), XDG_CACHE_HOME=str(root / "cache"),
               XDG_CONFIG_HOME=str(root / "config"), OBOBSANG_PROFILE=str(root / "guard"))
    for step in [str(fixture), "resume"]:
        env["OBOBSANG_TEST_PLUGIN_PANEL"] = step
        result = subprocess.run([binary], env=env, timeout=90, stdout=subprocess.PIPE,
                                stderr=subprocess.STDOUT, text=True)
        if result.returncode or "desktop smoke passed" not in result.stdout:
            raise RuntimeError(result.stdout)
        db, = (root / "profile").glob("*/isolated-smoke/notes.sqlite")
        with sqlite3.connect(db.as_uri() + "?mode=ro", uri=True) as conn:
            raw, = conn.execute("SELECT files FROM plugin_storage WHERE name='obobsang-reading'").fetchone()
            files = json.loads(raw)
            assert list(files) == ["reading.json"]
            assert json.loads(files["reading.json"]) == {"count": 1}
        conn.close()
    print("Plugin toolbar, menu, tab, dock, save confirmation, restart and disable passed.")


if __name__ == "__main__":
    with tempfile.TemporaryDirectory(prefix="obobsang-panel-") as tmp:
        exercise(Path(sys.argv[1]).resolve(strict=True), Path(tmp))
