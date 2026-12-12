"""Exercise both directions, timer and local undo in the isolated Tauri smoke profile."""
import argparse
import json
import os
from pathlib import Path
import subprocess
import tempfile
import time

from pair_sync import WORKSPACE, peer, s3_compat, structure
from sync_updates import files


def run(args, root):
    go=s3_compat.build(root,args)
    source=root/"original/data"
    for name,data in structure(source).items():
        if name.endswith(".sy"):
            (source/name).write_text(json.dumps(json.loads(data),sort_keys=True,ensure_ascii=False,separators=(",",":")))
    initial=files(source)
    profile=root/"profile"
    cli=args.cli.resolve()
    with s3_compat.server() as bucket:
        cfg=bucket.settings
        secrets=[cfg[k].encode() for k in ("key","secret_key","access_key")]
        s3_compat.native(go,cfg,source.parent,"push")
        fixture=root/"fixture.json"
        fixture.write_text(json.dumps(dict(cfg,source=str(source.parent))))
        env=dict(os.environ,XDG_DATA_HOME=str(profile),XDG_CONFIG_HOME=str(root/"cfg"),
                 XDG_CACHE_HOME=str(root/"cache"),OBOBSANG_TEST_PAIR=str(fixture))
        p=subprocess.Popen([args.desktop.resolve()],env=env,stdout=subprocess.PIPE,stderr=subprocess.STDOUT)
        try:
            timeout=time.monotonic()+75
            while time.monotonic()<timeout and p.poll() is None:
                with bucket.lock:
                    n=sum(method=="PUT" and key=="repo/refs/latest" for method,key,_ in bucket.requests)
                    done=n==2 and "repo/lock-sync" not in bucket.files
                if done:
                    s3_compat.native(go,cfg,root/"intermediate","pull")
                    assert b"saved in the app" in b"".join(files(root/"intermediate/data").values())
                    peer(cli,s3_compat,cfg,root/"peer","received in the app",True)
                    break
                time.sleep(.1)
            output,_=p.communicate(timeout=100)
        finally:
            if p.poll() is None:
                p.kill()
                p.wait()
        assert all(k not in output for k in secrets)
        if p.returncode!=0 or b"desktop smoke passed" not in output:
            raise RuntimeError(output.decode(errors="replace"))
        assert sum(m=="PUT" and k=="repo/refs/latest" for m,k,_ in bucket.requests)==3
        assert "repo/lock-sync" not in bucket.files
        s3_compat.native(go,cfg,root/"final","pull")
        assert files(root/"final/data")==files(root/"peer/data")
        assert initial==files(source)
        for path in profile.rglob("*"):
            if path.is_file():
                data=path.read_bytes()
                assert all(k not in data for k in secrets)
        print("Paired sync permissions, automatic upload, remote edit and addition, undo and Go readback passed")


if __name__=="__main__":
    parser=argparse.ArgumentParser(description=__doc__)
    parser.add_argument("desktop",type=Path)
    parser.add_argument("cli",type=Path)
    parser.add_argument("--kernel",type=Path,default=WORKSPACE/"siyuanVIP/kernel")
    parser.add_argument("--toolchain",type=Path,default=WORKSPACE/".siyuan-dev")
    with tempfile.TemporaryDirectory(prefix="pair-desktop-") as tmp:
        run(parser.parse_args(),Path(tmp))
