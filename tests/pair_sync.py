"""Two-direction session tests against native DejaVu and disposable loopback services."""
import argparse
import json
from pathlib import Path
import select
import shutil
import subprocess
import sys
import tempfile
import time
from unittest.mock import patch

sys.dont_write_bytecode = True
from automatic_backup import WORKSPACE, service, s3_compat, webdav_compat
from sync_updates import files
from sync_updates_desktop import BOX, DOC, TARGET, structure

TITLE = "传输 🌱"
NEW = "20261027110500-doc0008"


class Client:
    def __init__(self, worker, root, cfg, source=None):
        self.root, self.config = root, cfg
        self.session = None
        if not root.exists():
            root.mkdir()
            (root / "synthetic-pair").touch()
            if source:
                shutil.copytree(source, root / "original/data")
            else:
                structure(root / "original/data")
        self.p = subprocess.Popen([worker], cwd=root, stdin=subprocess.PIPE, stdout=subprocess.PIPE,
                                  stderr=subprocess.PIPE)
        assert self.call("status")["phase"] == "stopped"

    def __enter__(self):
        return self

    def __exit__(self, *exc):
        self.p.stdin.close()
        if exc[0]:
            self.p.kill()
        try:
            self.p.wait(timeout=20)
        finally:
            if self.p.poll() is None:
                self.p.kill()
                self.p.wait()
            self.check(self.p.stderr.read())
            self.p.stderr.close()
            self.p.stdout.close()

    def check(self, data):
        for field in ("key", "access_key", "password", "secret_key", "username"):
            if self.config.get(field):
                assert self.config[field].encode() not in data, "credentials in output"

    def call(self, op, reject=False, **data):
        data.update(op=op, session=self.session)
        if op in ("preview", "old_start", "old_pull"):
            data["config"] = self.config
        self.p.stdin.write(webdav_compat.line(data))
        self.p.stdin.flush()
        assert select.select([self.p.stdout], [], [], 70)[0], op
        line = self.p.stdout.readline()
        self.check(line)
        assert line, op
        value = json.loads(line)
        assert ("error" in value) == reject, (op, value.get("error"))
        return value.get("ok", value.get("error"))

    def enable(self, old=False):
        preview = self.call("preview")
        self.session = preview["session"]
        assert preview["phase"] == "review" and preview["files"] >= 3 and preview["latest"]
        if old:
            self.call("old_confirm", True, confirmation=preview["confirmation"])
            self.call("old_start", True)
            self.call("old_pull", True)
            self.call("probe", True)
        status = self.call("confirm", confirmation=preview["confirmation"])
        assert status["phase"] == "waiting" and status["base"]
        assert status["uploads"] == status["downloads"] == 0
        assert status["recovery"]["completed"]
        return status

    def cycle(self, reject=False, **kwargs):
        pending = self.call("probe")
        assert pending["phase"] == "pending"
        return self.call("step", reject, request=pending["request"], **kwargs)


def change(data, text, child=False):
    path = data / BOX / f"{DOC}.sy"
    doc = json.loads(path.read_bytes())
    doc["Children"][0]["Children"][0]["Data"] = text
    def save(dest):
        dest.write_text(json.dumps(doc, ensure_ascii=False, separators=(",", ":")))
    save(path)
    if child:
        doc["ID"] = doc["Properties"]["id"] = NEW
        doc["Properties"]["title"] = "远端子文档"
        doc["Children"][0]["ID"] = "20261027110500-par0008"
        doc["Children"][0]["Children"][0]["Data"] = "added remotely"
        (data / BOX / DOC).mkdir(exist_ok=True)
        save(data / BOX / DOC / f"{NEW}.sy")


def peer(cli, provider, cfg, path, text, child=False):
    prefix, command = ("s3", provider.s3) if provider == s3_compat else ("webdav", provider.dav)
    path.mkdir()
    previous, data, next_repo = path / "previous", path / "data", path / "next"
    head = command(cli, cfg, prefix+"-pull", previous)
    webdav_compat.local(cli, cfg, "repo-restore", previous, data)
    change(data, text, child)
    webdav_compat.local(cli, cfg, "repo-create", data, next_repo, previous)
    command(cli, cfg, prefix+"-push", next_repo, head["token"])
    return data


def run(args, root, provider):
    out = {}
    with service(args, root, provider) as (go, cfg, read):
        first = root / "first"
        with Client(args.worker, first, cfg) as c:
            provider.native(go, cfg, first / "baseline", "push")
            start = read()
            initial = c.enable(old=True)
            assert c.call("probe")["phase"] == "waiting" and start == read()
            c.call("edit", name=TITLE, text="first publication")
            c.call("add", name="新笔记", text="created locally")
            sent = c.cycle()
            assert sent["uploads"] == 1 and sent["downloads"] == 0 and len(sent["changes"]) == 2
            assert sent["latest"] != initial["latest"]
            published = read()
            assert c.call("probe")["phase"] == "waiting" and published == read()
            provider.native(go, cfg, root / "go-received", "pull")
            received = b"".join(files(root / "go-received/data").values())
            assert b"first publication" in received and b"created locally" in received
            out["local_edit_add"] = True
            c.call("edit", name="目标目录", text="disjoint local change")
            latest = peer(args.cli, provider, cfg, root / "peer1", "peer edit", True)
            before = read()
            received = c.cycle()
            assert received["uploads"] == 1 and received["downloads"] == 1 and received["outgoing"]
            assert received["undo"] and len(received["applied"]) == 2 and read() == before
            assert c.call("get", name=TITLE)["body"] == "peer edit"
            assert c.call("get", name="远端子文档")["body"] == "added remotely"
            sent = c.cycle()
            assert sent["uploads"] == 2 and sent["downloads"] == 1 and not sent["outgoing"]
            assert sent["changes"] == [f"{BOX}/{TARGET}.sy"]
            after = read()
            assert c.call("probe")["phase"] == "waiting" and after == read()
            provider.native(go, cfg, root / "go-merged", "pull")
            latest = root / "go-merged/data"
            result = b"".join(files(latest).values())
            assert all(v in result for v in (b"peer edit", b"disjoint local change", b"added remotely"))
            out["disjoint_pull_then_push"] = True
            recovery = Path(received["recovery"]["local"])
            webdav_compat.local(args.cli, cfg, "repo-restore", recovery, root / "before")
            restored = b"".join(files(root / "before").values())
            assert b"first publication" in restored and b"disjoint local change" in restored
            assert b"added remotely" not in restored
            undone = c.call("undo", token=received["undo"])
            assert undone["phase"] == "stopped" and undone["base"] == received["recovery"]["previous"]
            assert c.call("get",name=TITLE)["body"] == "first publication"
            assert not any(n["title"] == "远端子文档" for n in c.call("tree"))
            assert c.call("get",name="目标目录")["body"] == "disjoint local change"
            c.call("probe", True)
            c.call("snapshot")
            assert files(first / "initial-copy") == files(first / "original/data")
            out["undo_stops_session"] = True
        with Client(args.worker, first, cfg) as c:
            history = c.call("history")
            assert any(h["local"] == str(recovery) and h["completed"] for h in history)
            c.call("preview", True)
            assert read() == after
            out["cold_recovery"] = True

        for case in ("draft", "stale", "trash", "attach"):
            with Client(args.worker, root / case, cfg, latest) as c:
                c.enable()
                if case in ("draft", "stale"):
                    c.call("edit", name=TITLE, text="unpublished")
                    pending = c.call("probe")
                    if case == "stale":
                        c.call("edit", name=TITLE, text="changed after probe")
                    c.call("step", True, request=pending["request"], ready=case!="draft")
                else:
                    c.call(case, name=TITLE)
                    c.cycle(True)
                assert c.call("status")["phase"] == "blocked" and after == read()
                out[case+"_stopped"] = True

        with Client(args.worker, root / "conflict", cfg, latest) as c:
            c.enable()
            c.call("edit",name=TITLE,text="local conflict")
            latest=peer(args.cli, provider, cfg, root / "peer2", "remote conflict")
            before=read()
            error=c.cycle(True)
            assert "冲突" in error and before == read()
            assert c.call("get", name=TITLE)["body"] == "local conflict"
            out["conflict_stopped"] = True
        if provider == s3_compat:
            faults(args, root, cfg, latest, read)
            out["cancel_disconnect_crash_uncertain"] = True
        for file in first.rglob("*"):
            if file.is_file():
                c.check(file.read_bytes())
    return out


def faults(args, root, cfg, latest, read):
    before = read()
    original = s3_compat.Handler.do_GET
    for mode in ("cancel", "disconnect"):
        with Client(args.worker, root / mode, cfg, latest) as c:
            c.enable()
            c.call("edit",name=TITLE,text="never publish")
            pending=c.call("probe")
            def interrupt(handler):
                if handler.path.endswith("repo/refs/latest"):
                    if mode == "cancel":
                        time.sleep(.25)
                    else:
                        return handler.error(503,"ServiceUnavailable")
                return original(handler)
            with patch.object(s3_compat.Handler,"do_GET",interrupt):
                c.call("cancel_step" if mode=="cancel" else "step",True,request=pending["request"])
            assert c.call("status")["phase"] == "blocked" and before==read()
    # Terminate this test process after its durable recovery marker and before
    # any object/lock PUT. Restart must not transmit or silently resume.
    interrupted=root / "interrupted"
    with Client(args.worker, interrupted, cfg, latest) as c:
        c.enable()
        c.call("edit",name=TITLE,text="before crash")
        request=c.call("probe")["request"]
        def terminate(handler):
            c.p.kill()
        with patch.object(s3_compat.Handler, "do_PUT",terminate):
            c.p.stdin.write(webdav_compat.line(dict(op="step",request=request,session=c.session)))
            c.p.stdin.flush()
            assert c.p.wait(timeout=30)<0
    with Client(args.worker,interrupted,cfg) as c:
        log=c.call("history")
        assert any(entry["kind"]=="publish" and not entry["completed"] for entry in log)
        assert before==read() and c.call("get",name=TITLE)["body"] == "before crash"
        assert not c.call("status")["session"]

    # Lose the sequence update after refs/latest commits. The uncertain
    # publication must never be retried in the background or reported undone.
    original_put = s3_compat.Handler.do_PUT
    with Client(args.worker,root/"uncertain",cfg,latest) as c:
        c.enable()
        c.call("edit",name=TITLE,text="primary reference committed")
        failed=[]
        def drop_sequence(handler):
            if "/repo/refs/latest-" in handler.path:
                failed.append(handler.path)
                handler.rfile.read(int(handler.headers.get("Content-Length","0")))
                return handler.error(503,"ServiceUnavailable")
            return original_put(handler)
        with patch.object(s3_compat.Handler,"do_PUT",drop_sequence):
            c.cycle(True)
        assert failed and read()["refs/latest"]!=before["refs/latest"]
        status=c.call("status")
        assert status["phase"]=="blocked" and not status["recovery"]["completed"]
        assert "lock-sync" not in read()
        now=read()
        c.call("probe",True)
        assert read()==now


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("worker", type=Path)
    parser.add_argument("--cli", type=Path, required=True)
    parser.add_argument("--kernel", type=Path, default=WORKSPACE / "siyuanVIP/kernel")
    parser.add_argument("--toolchain", type=Path, default=WORKSPACE / ".siyuan-dev")
    parser.add_argument("--report", type=Path)
    args=parser.parse_args()
    args.worker, args.cli=args.worker.resolve(),args.cli.resolve()
    results={}
    for provider in (s3_compat,webdav_compat):
        with tempfile.TemporaryDirectory(prefix="pair-sync-") as name:
            results[provider.__name__]=run(args,Path(name),provider)
            print(provider.__name__,results[provider.__name__],flush=True)
    if args.report:
        with args.report.open("x",encoding="utf-8") as out:
            json.dump(results,out,indent=2)
            out.write("\n")
