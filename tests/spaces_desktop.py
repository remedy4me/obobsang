"""Linux smoke build, synthetic directories and isolated app data only."""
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


def seed(root):
    book = root / "data/20261207001236-book001"
    (book / ".siyuan").mkdir(parents=True)
    (book / ".siyuan/conf.json").write_text('{"name":"独立源"}', encoding="utf-8")
    for num, (title, text) in enumerate([("定位目标", "跨库隔离成功"), ("另一篇", "保存另一篇内容")], 1):
        doc = {
            "ID": f"20261207004236-page00{num}", "Type": "NodeDocument", "Spec": "2",
            "Properties": {"title": title}, "Children": [
                {"ID": f"20261207004336-para00{num}", "Type": "NodeParagraph",
                 "Children": [{"Type": "NodeText", "Data": text}]}],
        }
        (book / (doc["ID"] + ".sy")).write_text(json.dumps(doc), encoding="utf-8")
    return "siyuan://blocks/20261207004336-para001"


def tree(root):
    return {p.relative_to(root): p.read_bytes() if p.is_file() else None for p in root.rglob("*")}


def notes(db):
    assert db.is_file(), db
    with closing(sqlite3.connect(db.as_uri() + "?mode=ro", uri=True, timeout=3)) as conn:
        assert conn.execute("pragma quick_check").fetchone()[0] == "ok"
        return dict(conn.execute("select title, body from notes where trash=0"))


def test(binary, root):
    source = root / "思源资料 # 1=2 +%"
    app = root / "xdg/io.github.remedy4me.obobsang/isolated-smoke"
    block = seed(source)
    original = tree(source)
    env = {k: v for k, v in os.environ.items() if not k.startswith("OBOBSANG_TEST_")}
    env.update(XDG_DATA_HOME=str(root / "xdg"), XDG_CACHE_HOME=str(root / "cache"),
               XDG_CONFIG_HOME=str(root / "config"), OBOBSANG_PROFILE=str(root / "release-guard"))
    headless = {k: v for k, v in dict(env, GDK_BACKEND="x11").items()
                if k not in {"DISPLAY", "WAYLAND_DISPLAY", "WAYLAND_SOCKET"}}

    def run(*args, scenario=None):
        result = subprocess.run([binary, *args],
                                env=dict(env, OBOBSANG_TEST_SPACES=scenario) if scenario else headless,
                                timeout=32 if scenario else 6, stdin=subprocess.DEVNULL, text=True,
                                stdout=subprocess.PIPE, stderr=subprocess.STDOUT, errors="replace")
        assert result.returncode == 0 and ("desktop smoke passed" in result.stdout) == bool(scenario), result.stdout
        print("workspace", scenario or "forward", "passed", flush=True)

    def entries():
        return {p.parent.name: json.loads(p.read_bytes()) for p in (app / "spaces").glob("*/space.json")}

    for args in [["--workspace", "relative"], ["--workspace="], ["--space-id", ".."],
                 ["--workspace", str(source), "--space-id=default"]]:
        result = subprocess.run([binary, *args], env=headless, capture_output=True, timeout=5)
        assert result.returncode == 2 and not app.exists(), (result.stderr, args)

    run(f"--workspace={source}", scenario="cancel")
    linked, = entries()
    linked_db = app / "spaces" / linked / "notes.sqlite"
    assert len(linked) == 64 and not notes(linked_db) and not (app / "notes.sqlite").exists()
    assert tree(source) == original
    run("--workspace", source / "data", "--open", block, scenario="import")
    assert len(entries()) == 1 and len(notes(linked_db)) == 2
    run(f"--workspace={source}", scenario="reopen")
    offline = root / "离线副本"
    source.rename(offline)
    run("--space-id", linked, scenario="reopen")
    offline.rename(source)

    # The new named and linked windows inherit the test mode. Both remain
    # open until we route an independent, headless file activation to each.
    output = queue.Queue()
    with subprocess.Popen([binary], env=dict(env, OBOBSANG_TEST_SPACES="concurrent"),
                          stdin=subprocess.PIPE, stdout=subprocess.PIPE, stderr=subprocess.STDOUT,
                          text=True, errors="replace", start_new_session=True) as proc:
        def read():
            for line in proc.stdout:
                output.put(line)
            output.put(None)

        reader = threading.Thread(target=read, daemon=True)
        reader.start()
        try:
            while True:
                line = output.get(timeout=38)
                if line is None:
                    raise RuntimeError("main space exited early")
                print(line, end="", flush=True)
                if line.startswith("INSTANCE spaces"):
                    break
            catalog = entries()
            assert len(catalog) == 2 and linked in catalog
            local, = (k for k in catalog if k != linked)
            local_db = app / "spaces" / local / "notes.sqlite"
            main_db = app / "notes.sqlite"
            draft = {"默认草稿": "仅保存在默认工作空间"}
            assert len(local) == 32 and not notes(local_db)
            assert notes(main_db) == draft and len(notes(linked_db)) == 2
            for target, title in [(f"--space-id={local}", "新空间接收"),
                                  (f"--workspace={source}", "源空间接收")]:
                path = root / (title + ".md")
                path.write_text("# " + title, encoding="utf-8")
                run(target, "--open", path)
            waiting = {linked, local}
            while waiting:
                line = output.get(timeout=24)
                if line is None or "desktop smoke failed" in line:
                    raise RuntimeError(f"child window failed: {line}")
                if line.startswith("SPACE_OK "):
                    waiting.remove(line.split()[1])
            assert len(notes(local_db)) == 1 and "新空间接收" in notes(local_db)
            assert len(notes(linked_db)) == 3 and "源空间接收" in notes(linked_db)
            assert notes(main_db) == draft
            proc.stdin.write("spaces\n")
            proc.stdin.flush()
            assert proc.wait(timeout=12) == 0
            reader.join(timeout=8)
            assert not reader.is_alive(), "child window did not close"
            assert "SPACE_OK default\n" in list(output.queue)
        finally:
            if proc.poll() is None:
                import signal
                os.killpg(proc.pid, signal.SIGTERM)
                proc.wait(timeout=8)
    assert tree(source) == original
    assert not (root / "release-guard").exists()
    assert len(list(root.rglob("notes.sqlite"))) == 3
    print("Three desktop spaces, separate drafts, two routed files and unchanged source verified.")


if __name__ == "__main__":
    with tempfile.TemporaryDirectory(prefix="obobsang-spaces-") as folder:
        test(str(Path(sys.argv[1]).resolve(strict=True)), Path(folder))
