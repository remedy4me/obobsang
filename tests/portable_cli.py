"""Verify a CLI build on a disposable copy of a populated api_fixture database.

On a Linux build host, --runner /path/to/wine64 can run a Windows CLI. The
fixture path stays on the host. The process sees only relative test file names.
"""

import argparse
from hashlib import sha256
import json
from pathlib import Path
import sqlite3
import subprocess
from tempfile import TemporaryDirectory


def exercise(args, root):
    runner = [str(args.runner.resolve(strict=True))] if args.runner else []
    command = runner + [str(args.cli.resolve(strict=True))]
    reference = [str(args.reference.resolve(strict=True))] if args.reference else None
    original = "样本 空间.sqlite"
    backup = "副本 一.sqlite"
    restored = "还原 文件.sqlite"
    with sqlite3.connect(args.fixture.resolve(strict=True).as_uri() + "?mode=ro", uri=True) as src:
        with sqlite3.connect(root / original) as dest:
            src.backup(dest)
            count = dest.execute("SELECT count(*) FROM notes").fetchone()[0]
            imported = {row[0] for row in dest.execute("SELECT source_path FROM books WHERE workspace IS NOT NULL")}
    src.close()
    dest.close()
    assert count > 0

    def execute(*words, body=None, expect_ok=True, tool=command):
        data = b"" if body is None else json.dumps(body, ensure_ascii=False).encode()
        result = subprocess.run([*tool, *words], input=data, cwd=root,
                                capture_output=True, timeout=120)
        if (result.returncode == 0) != expect_ok:
            raise AssertionError((words, result.returncode, result.stderr.decode(errors="replace")[-600:]))
        return result.stdout

    def api(file, endpoint, method="query", **body):
        words = (method, file, "/api/" + endpoint)
        reply = json.loads(execute(*words, body=body))
        assert reply["code"] == 0, (endpoint, reply.get("msg"))
        if reference and method == "query":
            assert reply == json.loads(execute(*words, body=body, tool=reference)), endpoint
        return reply["data"]

    execute("check", original)
    books = api(original, "notebook/lsNotebooks")["notebooks"]
    book = next(b["id"] for b in books if not b["closed"] and b["id"] in imported)
    api(original, "notebook/getNotebookInfo", notebook=book)
    api(original, "notebook/getNotebookConf", notebook=book)
    api(original, "filetree/listDocsByPath", notebook=book, path="/")
    execute("backup", original, backup)
    before = sha256((root / backup).read_bytes()).digest()
    execute("backup", original, backup, expect_ok=False)
    assert before == sha256((root / backup).read_bytes()).digest()
    execute("restore", backup, restored)
    execute("check", restored)
    assert books == api(restored, "notebook/lsNotebooks")["notebooks"]
    doc = api(restored, "filetree/createDocWithMd", "write", notebook=book,
              path="/跨平台 文档", markdown="中文内容 🌿\n\n检查换行")
    assert api(restored, "filetree/getHPathByID", id=doc) == "/跨平台 文档"
    api(restored, "filetree/renameDocByID", "write", id=doc, title="改名 Ω")
    assert api(restored, "filetree/getHPathByID", id=doc) == "/改名 Ω"
    assert "中文内容 🌿" in api(restored, "block/getBlockDOM", id=doc)["dom"]
    execute("check", restored)
    for name, added in [(original, 0), (backup, 0), (restored, 1)]:
        with sqlite3.connect((root / name).as_uri() + "?mode=ro", uri=True) as conn:
            assert conn.execute("PRAGMA integrity_check").fetchone() == ("ok",)
            assert not conn.execute("PRAGMA foreign_key_check").fetchall()
            assert conn.execute("SELECT count(*) FROM notes").fetchone()[0] == count + added
        conn.close()
    print(f"Passed for {count} original documents. Unicode paths, copy, restore, guarded writes and queries verified.")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("cli", type=Path)
    parser.add_argument("fixture", type=Path)
    parser.add_argument("--runner", type=Path)
    parser.add_argument("--reference", type=Path)
    with TemporaryDirectory(prefix="portable-cli-") as tmp:
        exercise(parser.parse_args(), Path(tmp))
