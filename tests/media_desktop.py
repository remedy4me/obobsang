"""Media WebView smoke with temporary profile and generated local fixtures."""
from contextlib import closing
import json
import os
from pathlib import Path
import sqlite3
import subprocess
import sys
import tempfile
sys.dont_write_bytecode=True
from media_compat import seed, DOC, AUDIO, SAMPLE

with tempfile.TemporaryDirectory() as work:
    root=Path(work)
    source=root/"source"
    seed(source,failures=True)
    def files():
        return {p:p.read_bytes() for p in source.rglob("*") if p.is_file()}
    before=files()
    env={k:v for k,v in os.environ.items() if not k.startswith("OBOBSANG_TEST_")}
    env.update(XDG_DATA_HOME=str(root/"data"),XDG_CONFIG_HOME=str(root/"config"),
               XDG_CACHE_HOME=str(root/"cache"),OBOBSANG_PROFILE=str(root/"release-guard"),
               OBOBSANG_TEST_MEDIA=str(source))
    result=subprocess.run([Path(sys.argv[1]).resolve()],env=env,timeout=120,stdin=subprocess.DEVNULL,
                          stdout=subprocess.PIPE,stderr=subprocess.STDOUT,text=True,errors="replace")
    assert result.returncode==0 and "desktop smoke passed" in result.stdout,result.stdout
    assert files()==before
    db,=(root/"data").glob("*/isolated-smoke/notes.sqlite")
    with closing(sqlite3.connect(db.as_uri()+"?mode=ro",uri=True)) as conn:
        note,rev,raw,original=conn.execute("SELECT id,revision,structure,source FROM notes WHERE source_id=?",(DOC,)).fetchone()
        assert rev==2 and original.encode()==before[source/SAMPLE]
        assert conn.execute("SELECT count(*) FROM history WHERE note=?",(note,)).fetchone()==(1,)
        mark=json.loads(raw)["Children"][-1]["Children"][0]
        assert mark["TextMarkAHref"]==AUDIO+"#t=2.250",mark
        assert "桌面时间标记" in mark["TextMarkTextContent"]
    print("Real WAV and VP8 playback, range, resume, failures, marker and cleanup verified.")
