"""Original-kernel vs Rust desktop storage, using only synthetic data on Linux."""
import argparse
import ctypes
from datetime import datetime
import json
from pathlib import Path
import shutil
import subprocess
import tempfile
import time
from unittest.mock import patch

from api_native import kernel_api, post, ROOT, BOX
from history_compat import seed, native_history, DOC, ORPHAN, OLD, BLOCKS
from notebook_compat import api, ready, files


def no_network():
    # The child may reply over an accepted loopback TCP socket but not initiate
    # connections, send datagrams or use io_uring. Fail closed if unavailable.
    sec = ctypes.CDLL("libseccomp.so.2")
    sec.seccomp_init.restype = ctypes.c_void_p
    ctx = ctypes.c_void_p(sec.seccomp_init(0x7fff0000))
    if not ctx:
        raise RuntimeError("seccomp")
    for syscall in (b"connect", b"sendto", b"sendmsg", b"sendmmsg", b"io_uring_setup"):
        number = sec.seccomp_syscall_resolve_name(syscall)
        if number < 0 or sec.seccomp_rule_add(ctx, 0x50001, number, 0):
            raise RuntimeError(syscall)
    if sec.seccomp_load(ctx):
        raise RuntimeError("cannot block outbound connections")


def requests(archives):
    for event in [
        ("clearRecentDocs", {}), ("getRecentDocs", {}),
        ("updateRecentDocOpenTime", {"rootID": DOC}), ("getRecentDocs", {"sortBy": "openAt"}),
        ("updateRecentDocViewTime", {"rootID": ORPHAN}),
        ("updateRecentDocCloseTime", {"rootID": DOC}), ("getRecentDocs", {"sortBy": "closedAt"}),
        ("updateRecentDocViewTime", {"rootID": DOC}), ("getRecentDocs", {"sortBy": "closedAt"}),
        ("batchUpdateRecentDocCloseTime", {"rootIDs": [DOC, DOC]}),
        ("getRecentDocs", {"sortBy": "openAt"}), ("clearRecentDocs", {}),
        ("updateRecentDocViewTime", {"rootID": DOC}), ("getRecentDocs", {"sortBy": "viewedAt"}),
        ("getRecentDocs", {"sortBy": "openAt"}), ("clearRecentDocs", {}),
        ("getOutlineStorage", {"docID": DOC}),
        ("setOutlineStorage", {"docID": DOC, "val": {"expandIds": [BLOCKS[DOC]]}}),
        ("getOutlineStorage", {"docID": DOC}), ("removeOutlineStorage", {"docID": DOC}),
        ("getOutlineStorage", {"docID": DOC}), ("getCriteria", {}),
        ("setCriterion", {"criterion": {"name": "阅读", "k": "archive", "idPath": [BOX],
            "types": {"heading": True, "mindmap": False}, "replaceTypes": {"text": True},
            "subTypes": {"heading": {"h2": True}}, "method": 1, "sort": 3}}),
        ("getCriteria", {}), ("setCriterion", {"criterion": {"name": "阅读", "k": "other"}}),
        ("getCriteria", {}), ("removeCriterion", {"name": "阅读"}), ("getCriteria", {}),
        ("setCriterion", {}),
    ]:
        yield "storage/" + event[0], event[1]
    key = "backlink:local:" + DOC
    for op, args in [
        ("getViewState", {}), ("patchViewState", {"values": {"section:backlink": False,
            "item:backmention:" + ORPHAN: True, "foldedBlockTypes": ["NodeList"]}}),
        ("patchViewState", {"values": {"section:backlink": True}, "removeKeys": ["foldedBlockTypes"]}),
        ("getViewState", {}), ("removeViewState", {}), ("getViewState", {})
    ]:
        yield "storage/" + op, dict(args, key=key)
    for path in archives:
        doc = Path(path).stem
        stamp = datetime.strptime(path.split("/")[2][:17], "%Y-%m-%d-%H%M%S")
        seconds = str(int(stamp.timestamp()))
        request = {"type": 3, "query": doc, "op": "all", "page": 1}
        yield "history/searchHistory", request
        yield "history/getHistoryItems", dict(request, created=seconds)
        yield "history/getDocHistoryContent", {"historyPath": path}
        yield "history/searchHistory", dict(request, query=OLD[doc], type=1)
        yield "history/getDocHistorySnapshots", {"id": doc, "created": [seconds], "op": "all"}


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("probe", type=Path)
    probe = parser.parse_args().probe.resolve()
    popen = subprocess.Popen
    with tempfile.TemporaryDirectory() as name:
        tmp = Path(name)
        primary = tmp / "kernel"
        primary.mkdir()
        workspace = primary / "workspace"
        fixture = tmp / "fixture"
        seed(workspace, True)
        seed(fixture, True)
        with patch("subprocess.Popen", lambda *a, **kw: popen(*a, **kw, preexec_fn=no_network)), \
             kernel_api(primary, ROOT.parent / "siyuanVIP/app", ROOT.parent / ".siyuan-dev/SiYuan-Kernel") as base:
            ready(base, BOX)
            def spaced_api(base, route, **kwargs):
                if route == "history/createDocHistory" and kwargs["id"] == ORPHAN:
                    # Reusing a second-level folder causes the Go indexer to add
                    # the first document twice, despite only one physical file.
                    time.sleep(1.05)
                return api(base, route, **kwargs)
            with patch("history_compat.api", spaced_api):
                paths = native_history(base, workspace)
            for rel in paths:
                dest = fixture / rel.lstrip("/")
                dest.parent.mkdir(parents=True, exist_ok=True)
                shutil.copyfile(workspace / rel.lstrip("/"), dest)
            cases = list(requests(paths))
            expected = [post(base, path, args) for path, args in cases]
        before = files(fixture)
        raw = "".join(json.dumps(["/api/" + path, args]) + "\n" for path, args in cases)
        lines = subprocess.check_output([probe, fixture], input=raw.encode(), timeout=30).splitlines()
        assert len(lines) == len(cases)
        assert files(fixture) == before
        for (path, args), native, line in zip(cases, expected, lines):
            rust = json.loads(line)
            if path == "storage/getRecentDocs":
                for result in (rust, native):
                    for row in result["data"]:
                        for k in ("viewedAt", "openAt", "closedAt"):
                            if k in row:
                                assert row[k] > 0
                                row[k] = 1
            if path == "history/getDocHistoryContent":
                for result in (rust, native):
                    data = result["data"]
                    assert OLD[data["rootID"]] in data.pop("content")
                    data.pop("isLargeDoc")
            assert native == rust, (path, args, native, rust)
        print(f"SiYuan storage and document history: {len(cases)} matched responses")


if __name__ == "__main__":
    main()
