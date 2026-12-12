"""Run the smoke-feature desktop binary in a new profile and parse both files."""
import os
from pathlib import Path
import subprocess
import sys
import tempfile
sys.dont_write_bytecode=True
from web_export_compat import seed, check_output, TEXT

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
               OBOBSANG_TEST_HTML=str(source))
    result=subprocess.run([Path(sys.argv[1]).resolve()],env=env,timeout=100,stdin=subprocess.DEVNULL,
                          stdout=subprocess.PIPE,stderr=subprocess.STDOUT,text=True,errors="replace")
    assert result.returncode==0 and "desktop smoke passed" in result.stdout,result.stdout
    assert before==files()
    folder,=(root/"data").glob("*/isolated-smoke/html")
    exports=list(folder.iterdir())
    assert len(exports)==2 and all(p.suffix==".html" for p in exports)
    outputs={TEXT in p.read_text():p for p in exports}
    for tree in (False,True):
        check_output(outputs[tree],tree)
    print("Desktop HTML export, scope changes, Markdown menu and opt-in image verified.")
