"""Exercise movement and individual trash consent in a disposable smoke profile."""
import os
from pathlib import Path
import sqlite3
import subprocess
import sys
import tempfile


def run(binary, root):
    env = {k: v for k, v in os.environ.items() if not k.startswith("OBOBSANG_TEST_")}
    env.update(XDG_DATA_HOME=str(root / "profile"), XDG_CACHE_HOME=str(root / "cache"),
               XDG_CONFIG_HOME=str(root / "config"), OBOBSANG_PROFILE=str(root / "guard"),
               OBOBSANG_TEST_SYNC_MOVES="1")
    result = subprocess.run([binary], env=env, timeout=90, stdout=subprocess.PIPE,
                            stderr=subprocess.STDOUT, text=True)
    if result.returncode or "desktop smoke passed" not in result.stdout:
        raise RuntimeError(result.stdout)
    db, = (root / "profile").glob("*/isolated-smoke/notes.sqlite")
    with sqlite3.connect(db.as_uri() + "?mode=ro", uri=True) as conn:
        assert conn.execute("""SELECT n.title,p.title,n.body FROM notes n JOIN notes p ON n.parent=p.id
                            WHERE n.source_id LIKE '%-sync002'""").fetchone() == (
            "已移动并改名", "目标父文档", "移动后的正文")
        assert conn.execute("""SELECT revision,trash FROM notes
                            WHERE source_id LIKE '%-sync001'""").fetchone() == (3, 0)
        assert conn.execute("""SELECT revision,trash FROM notes
                            WHERE source_id LIKE '%-sync004'""").fetchone() == (1, 0)
    conn.close()
    print("Sync movement, source rename, individual consent and local restore passed.")


if __name__ == "__main__":
    with tempfile.TemporaryDirectory(prefix="obobsang-sync-moves-") as tmp:
        run(Path(sys.argv[1]).resolve(strict=True), Path(tmp))
