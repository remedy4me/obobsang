"""Exercise a Linux --features smoke build with a private, disposable profile."""

import json
import os
from pathlib import Path
import sqlite3
import subprocess
import sys
import tempfile


def run(binary, root):
    native = root / "样本 +#%.sy"
    markdown = root / "文档 #+% 1.md"
    block = "20261212000000-fopen02"
    native.write_text(json.dumps({
        "ID": "20261212000000-fopen01", "Type": "NodeDocument", "Spec": "2",
        "Properties": {"title": "启动样本"},
        "Children": [{"ID": block, "Type": "NodeParagraph", "Children": [
            {"Type": "NodeText", "Data": "原始内容"}]}],
    }, ensure_ascii=False), encoding="utf-8")
    markdown.write_bytes("# 章节\r\n\r\n**重点**".encode("utf-8"))
    originals = {p: p.read_bytes() for p in (native, markdown)}
    env = dict(os.environ, XDG_DATA_HOME=str(root / "data"),
               XDG_CACHE_HOME=str(root / "cache"), XDG_CONFIG_HOME=str(root / "config"),
               OBOBSANG_PROFILE=str(root / "release-guard"))
    for scenario, target, count in [
        ("cancel", native, 0), ("import", native.as_uri(), 1),
        ("markdown", markdown.as_uri(), 2), ("existing", native, 2),
        ("link", f"siyuan://blocks/{block}?focus=1#x", 2),
    ]:
        result = subprocess.run([binary, "--open", target], timeout=30,
                                env=dict(env, OBOBSANG_TEST_LAUNCH=scenario),
                                stdout=subprocess.PIPE, stderr=subprocess.STDOUT, text=True)
        if result.returncode or "desktop smoke passed" not in result.stdout:
            raise RuntimeError(f"{scenario} failed\n{result.stdout}")
        db, = (root / "data").glob("*/isolated-smoke/notes.sqlite")
        with sqlite3.connect(db.as_uri() + "?mode=ro", uri=True) as conn:
            assert conn.execute("SELECT count(*) FROM notes").fetchone() == (count,)
            if count:
                source, = conn.execute("SELECT source FROM notes WHERE title='启动样本'").fetchone()
                assert source.encode() == originals[native]
        conn.close()
        assert all(p.read_bytes() == content for p, content in originals.items())
        print(f"desktop {scenario} passed, {count} saved notes", flush=True)


if __name__ == "__main__":
    with tempfile.TemporaryDirectory(prefix="obobsang-open-") as folder:
        run(Path(sys.argv[1]).resolve(strict=True), Path(folder))
