"""Desktop smoke test for both export buttons, import and duplicate rejection."""
import json
import os
from pathlib import Path
import sqlite3
import subprocess
import sys
import tempfile
import zipfile
from contextlib import closing

with tempfile.TemporaryDirectory() as work:
    root = Path(work)
    source = root / "临时测试.sy.zip"
    doc, child = "20261027110100-doc0001", "20261027110200-child01"
    with zipfile.ZipFile(source, "x", zipfile.ZIP_DEFLATED) as archive:
        archive.writestr("单本/.siyuan/conf.json", json.dumps({"name": "单本", "closed": True}))
        for i, path, title in [(doc, doc, "原始标题"), (child, doc + "/" + child, "子文档")]:
            archive.writestr("单本/" + path + ".sy", json.dumps({
                "ID": i, "Spec": "2", "Type": "NodeDocument",
                "Properties": {"title": title, "id": i, "type": "doc", "updated": i[:14]},
                "Children": []}, ensure_ascii=False))
    original = source.read_bytes()
    env = {k:v for k,v in os.environ.items() if not k.startswith("OBOBSANG_TEST_")}
    env.update(XDG_DATA_HOME=str(root / "data"), XDG_CONFIG_HOME=str(root / "config"),
               XDG_CACHE_HOME=str(root / "cache"), OBOBSANG_PROFILE=str(root / "release-guard"),
               OBOBSANG_TEST_PACKAGE=str(source))
    result = subprocess.run([Path(sys.argv[1]).resolve()], env=env, timeout=90, stdin=subprocess.DEVNULL,
                            stdout=subprocess.PIPE, stderr=subprocess.STDOUT, text=True, errors="replace")
    assert result.returncode == 0 and "desktop smoke passed" in result.stdout, result.stdout
    db, = (root / "data").glob("*/isolated-smoke/notes.sqlite")
    assert source.read_bytes() == original
    with closing(sqlite3.connect(db.as_uri()+"?mode=ro", uri=True)) as conn:
        assert conn.execute("SELECT count(*) FROM workspaces").fetchone() == (1,)
        assert conn.execute("SELECT count(*) FROM notes").fetchone() == (2,)
    for kind in ["book", "tree"]:
        output, = (db.parent/"packages").glob(kind+"-*.sy.zip")
        with zipfile.ZipFile(output) as archive:
            assert archive.testzip() is None
            assert any(p.endswith("/.siyuan/conf.json") for p in archive.namelist()) == (kind == "book")
            titles = {json.loads(archive.read(p))["Properties"]["title"] for p in archive.namelist() if p.endswith(".sy")}
            assert titles == {"桌面已改名", "子文档"}, titles
    print("SY package desktop import, current exports, no overwrite and conflict rollback verified.")
