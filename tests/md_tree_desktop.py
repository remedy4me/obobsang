"""Run the desktop smoke with isolated data and a generated Markdown directory."""
import os
from pathlib import Path
import sqlite3
from contextlib import closing
import subprocess
import sys
import tempfile
import zipfile
sys.dont_write_bytecode=True
from md_tree_compat import DATA,seed
with tempfile.TemporaryDirectory() as work:
    root=Path(work)
    source=root/"source"
    seed(source)
    def files():
        return {p:p.read_bytes() for p in source.rglob("*") if p.is_file()}
    before=files()
    env={k:v for k,v in os.environ.items() if not k.startswith("OBOBSANG_TEST_")}
    env.update(XDG_DATA_HOME=str(root/"data"),XDG_CONFIG_HOME=str(root/"config"),
               XDG_CACHE_HOME=str(root/"cache"),OBOBSANG_PROFILE=str(root/"release-guard"),
               OBOBSANG_TEST_MD_TREE=str(source))
    result=subprocess.run([Path(sys.argv[1]).resolve()],env=env,timeout=110,stdin=subprocess.DEVNULL,
                          stdout=subprocess.PIPE,stderr=subprocess.STDOUT,text=True,errors="replace")
    assert result.returncode==0 and "desktop smoke passed" in result.stdout,result.stdout
    assert files()==before
    db,=(root/"data").glob("*/isolated-smoke/notes.sqlite")
    with closing(sqlite3.connect(db.as_uri()+"?mode=ro",uri=True)) as conn:
        assert conn.execute("SELECT count(*) FROM notes c JOIN notes p ON c.parent=p.id WHERE c.title='Part' AND p.title='Paper'").fetchone()==(1,)
        assert conn.execute("SELECT data FROM attachments").fetchall()==[(DATA,)]
    package,=(db.parent/"markdown").glob("*.zip")
    with zipfile.ZipFile(package) as z:
        assert sorted(z.namelist())==["Paper.md","Paper/Part.md","assets/file-0001.txt"]
        assert z.read("assets/file-0001.txt")==DATA
        assert b"Paper/Part.md#Notes" in z.read("Paper.md")
    print("Markdown directory, stale preview, selected dependencies and tree archive verified.")
