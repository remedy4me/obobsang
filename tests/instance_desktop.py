"""Exercise Linux single-instance forwarding using an isolated --features smoke build."""

from contextlib import closing
import json
import os
from pathlib import Path
import queue
import sqlite3
import subprocess
import sys
import tempfile
import threading
import time


def run(binary, root):
    first = root / "先预览 #+% 1.md"
    first.write_bytes("# 取消此文件\r\n".encode())
    native = root / "转发 #+%.sy"
    block = "20261212000000-queue02"
    native.write_text(json.dumps({
        "ID": "20261212000000-queue01", "Type": "NodeDocument", "Spec": "2",
        "Properties": {"title": "转发样本"},
        "Children": [{"ID": block, "Type": "NodeParagraph", "Children": [
            {"Type": "NodeText", "Data": "转发目标"}]}],
    }, ensure_ascii=False), encoding="utf-8")
    originals = {p: p.read_bytes() for p in (first, native)}
    env = {k: v for k, v in os.environ.items() if not k.startswith("OBOBSANG_TEST_")}
    env.update(XDG_DATA_HOME=str(root / "data"), XDG_CACHE_HOME=str(root / "cache"),
               XDG_CONFIG_HOME=str(root / "config"), OBOBSANG_PROFILE=str(root / "release-guard"),
               OBOBSANG_TEST_INSTANCE="1")
    # Forwarding must finish before Tauri/GTK initializes in a second process.
    headless = env.copy()
    for name in ("DISPLAY", "WAYLAND_DISPLAY", "WAYLAND_SOCKET"):
        headless.pop(name, None)
    headless["GDK_BACKEND"] = "x11"

    def forward(*args):
        start = time.monotonic()
        result = subprocess.run([binary, *args], env=headless, timeout=5, stdin=subprocess.DEVNULL,
                                stdout=subprocess.PIPE, stderr=subprocess.STDOUT,
                                text=True, errors="replace")
        if result.returncode or "INSTANCE " in result.stdout or "desktop smoke passed" in result.stdout:
            raise RuntimeError(f"secondary {args} exited {result.returncode}\n{result.stdout}")
        print(f"forwarded {args or '(empty)'} in {time.monotonic() - start:.3f}s", flush=True)

    def verify(step):
        db, = (root / "data").glob("*/isolated-smoke/notes.sqlite")
        with closing(sqlite3.connect(db.as_uri() + "?mode=ro", uri=True)) as conn:
            rows = conn.execute("SELECT title,body,source,trash FROM notes ORDER BY id").fetchall()
        if step in ("first", "queued", "review"):
            if rows:
                raise RuntimeError(f"{step}: imported without confirmation: {rows}")
            return
        draft = "链接跳转前的草稿 🌱" if step in ("saved", "closed", "reopened") else "再次启动应保留当前笔记"
        if (len(rows) != 2 or rows[0][0] != "转发样本" or rows[0][2] != originals[native].decode()
                or rows[0][3] != 0 or rows[1] != ("保留中的笔记", draft, None, 0)):
            raise RuntimeError(f"{step}: unexpected persisted notes: {rows}")

    requests = {
        "first": ("--open", first),
        "queued": ("--open", native.as_uri()),
        "review": None,
        "empty": (),
        "link": ("--open", f"siyuan://blocks/{block}?focus=1#test"),
        "saved": None,
        "closed": ("--open", f"siyuan://blocks/{block}"),
        "reopened": None,
    }
    with subprocess.Popen([binary], env=env, stdin=subprocess.PIPE, stdout=subprocess.PIPE,
                          stderr=subprocess.STDOUT, text=True, errors="replace") as main:
        events = queue.Queue()
        log = []

        def drain():
            for line in main.stdout:
                log.append(line)
                if line.startswith("INSTANCE "):
                    events.put(line.strip())
            events.put(None)

        reader = threading.Thread(target=drain, daemon=True)
        reader.start()
        try:
            for step, args in requests.items():
                try:
                    event = events.get(timeout=20)
                except queue.Empty as exc:
                    raise RuntimeError(f"timed out waiting for {step}") from exc
                if event != f"INSTANCE {step}":
                    raise RuntimeError(f"expected {step}, received {event}")
                verify(step)
                if args is not None:
                    forward(*args)
                if step == "closed":  # Native destruction event, no JS caller left.
                    continue
                # Acknowledge only after the secondary has exited. The JS
                # driver keeps the first dialog open until the queued ack.
                main.stdin.write(step + "\n")
                main.stdin.flush()
            main.wait(timeout=15)
            reader.join(timeout=2)
            if main.returncode or "desktop smoke passed" not in "".join(log):
                raise RuntimeError(f"primary exited {main.returncode}")
        finally:
            if main.poll() is None:
                main.kill()
                main.wait()
            reader.join(timeout=2)
            print("".join(log), end="", flush=True)
    verify("saved")
    if any(p.read_bytes() != content for p, content in originals.items()):
        raise RuntimeError("startup documents changed on disk")
    print("single-instance desktop forwarding passed", flush=True)


if __name__ == "__main__":
    with tempfile.TemporaryDirectory(prefix="obobsang-instance-") as folder:
        run(Path(sys.argv[1]).resolve(strict=True), Path(folder))
