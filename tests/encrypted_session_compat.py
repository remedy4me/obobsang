"""Linux, local synthetic SiYuan notebook -> isolated Rust edit -> native unlock.

No real credentials or user workspaces. The Go fixture, kernel scratch space
and inputs are confined to private tmpfs. Trace only file opens, never read
or write buffers. No report is written unless --report is supplied.
"""

import argparse
import json
import os
from pathlib import Path
import secrets
import shutil
import subprocess
import sys
import tempfile

sys.dont_write_bytecode = True
from encrypted_notebook_compat import ROOT, KEY, TEXT, ROW, api, create, files, kernel, state


def execute(args, root, source, backup, lines, output=None, *, reject=False):
    # Send all secrets through a pipe. Only immutable simulated paths are argv.
    command = [args.worker, source, backup, output or "--discard"]
    trace = ["strace", "-qq", "-f", "-e", "trace=open,openat,openat2,creat,memfd_create"]
    request = ("\n".join(lines) + "\n").encode()
    run = subprocess.run(trace + command, cwd=root, input=request, capture_output=True,
                         env=dict(os.environ, HOME=str(root)), timeout=90)
    assert all(v.encode() not in run.stdout + run.stderr for v in lines + [TEXT, ROW])
    assert (run.returncode == 1 if reject else run.returncode == 0), "worker status mismatch"
    log = run.stderr.decode("utf-8", errors="replace").splitlines()
    assert log and any("openat(" in line for line in log)
    assert not any("creat(" in line or "memfd_create(" in line or "O_TMPFILE" in line for line in log)
    writable = [line for line in log if any(flag in line for flag in ("O_RDWR", "O_WRONLY", "O_CREAT"))]
    if reject or output is None:
        assert not writable and (output is None or not output.exists())
    else:
        # No extra file, including a deleted temporary SQLite file or journal.
        # Even transient creations must equal the published file count.
        assert len(writable) == len(files(output)), "unexpected writable file opens"
        assert all(all(flag in line for flag in ["O_CREAT", "O_EXCL", "O_WRONLY"]) for line in writable)
    if reject:
        assert not run.stdout
        return
    result = json.loads(run.stdout)
    assert result["locked"] is True
    if output is None:
        assert result["result"] == {"discarded": True}
    else:
        assert result["result"] == {"documents": 2, "assets": 1, "av_files": 2}
    return {"writable_opens": len(writable), **result}


def run(args, root):
    old, master, fresh, wrong = [secrets.token_urlsafe(32) for _ in range(4)]
    marker = "追加合成段落 " + secrets.token_hex(24)
    fixture, reference = create(args, root, old, master)
    box, parent, child, link, _, av = fixture
    native = root / "native" / box
    backup = root / "native.json"
    output = root / "new-data"
    saved, key = files(native), backup.read_bytes()
    execute(args, root, native, backup, [wrong], reject=True)
    execute(args, root, native, backup, [master, marker, wrong, fresh], output, reject=True)
    damaged = root / "damaged" / box
    shutil.copytree(native, damaged)
    encrypted = [Path(parent + ".sy"), Path(parent) / (child + ".sy"),
                 Path(link.split("?")[0]), Path("storage/av/blocks.msgpack"), Path(f"storage/av/{av}.json")]
    for rel in encrypted:
        item = damaged / rel
        original = item.read_bytes()
        data = bytearray(original)
        data[-8] ^= 1
        item.write_bytes(data)
        execute(args, root, damaged, backup, [master, marker], reject=True)
        item.write_bytes(original)
    discard = execute(args, root, native, backup, [master, marker])
    receipt = execute(args, root, native, backup, [master, marker, master, fresh], output)
    assert files(native) == saved and backup.read_bytes() == key
    assert (output / KEY).read_bytes() != key
    for rel in encrypted:
        before, after = (native / rel).read_bytes(), (output / box / rel).read_bytes()
        assert before[:4] == after[:4] and before[:4] in (b"SYAE", b"SENC") and before != after
    for value in files(output).values():
        assert not any(s.encode() in value for s in (old, master, fresh, TEXT, ROW, marker, "discarded-marker"))
    execute(args, root, output / box, output / KEY, [master], reject=True)
    with kernel(args, output) as (base, _):
        api(base, "notebook/unlockAndOpenNotebook", notebook=box, password=fresh)
        actual = state(base, fixture)
        assert marker in actual[parent] and "discarded-marker" not in actual[parent]
        assert all(actual[k] == v for k, v in reference.items() if k != parent)
        api(base, "notebook/lockNotebook", notebook=box)
    assert files(native) == saved and backup.read_bytes() == key
    return dict(discard=discard, save=receipt, source_unchanged=True,
                rejected=["wrong unlock", "wrong save", "prior password after rekey",
                          "damaged parent", "damaged child", "damaged attachment", "damaged AV index", "damaged AV"],
                native_verified=["book metadata", "added paragraph", "undo", "hierarchy", "AV row", "attachment SHA-256"])


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("worker", type=Path, help="--no-default-features --example encrypted_session")
    parser.add_argument("--app", type=Path, default=ROOT.parent / "siyuanVIP/app")
    parser.add_argument("--kernel", type=Path, default=ROOT.parent / ".siyuan-dev/SiYuan-Kernel")
    parser.add_argument("--report", type=Path)
    args = parser.parse_args()
    args.app, args.kernel, args.worker = args.app.resolve(), args.kernel.resolve(), args.worker.resolve()
    if not __debug__ or not shutil.which("strace"):
        raise RuntimeError("enable Python assertions and install strace")
    if len(Path("/proc/swaps").read_text().splitlines()) != 1 or not any(
            line.split()[1:3] == ["/dev/shm", "tmpfs"] for line in Path("/proc/mounts").read_text().splitlines()):
        raise RuntimeError("requires swap off and tmpfs /dev/shm")
    with tempfile.TemporaryDirectory(dir="/dev/shm") as tmp:
        tempfile.tempdir = tmp
        for name in ("TMPDIR", "SQLITE_TMPDIR", "XDG_CACHE_HOME", "XDG_CONFIG_HOME", "XDG_DATA_HOME"):
            os.environ[name] = tmp
        receipt = run(args, Path(tmp))
    if args.report:
        with args.report.open("x", encoding="utf-8") as out:
            json.dump(receipt, out, ensure_ascii=False, indent=2)
            out.write("\n")
    print(json.dumps(receipt, ensure_ascii=False))


if __name__ == "__main__":
    main()
