"""Exercise the real Tauri conflict picker using disposable encrypted repositories."""
import argparse
import json
import os
from pathlib import Path
import subprocess
import tempfile

from merge_compat import BOX, DOC, doc, fingerprint, snapshot, write
from webdav_compat import compare, config, local


def run(args, root):
    cli = args.cli.resolve()
    settings = config()
    key = settings["key"]
    original = root / "original"
    notebook = f"{BOX}/{DOC}.sy"
    write(original, f"{BOX}/.siyuan/conf.json", '{"name":"公开测试本","closed":false}')
    write(original, notebook, doc(DOC, "初始正文"))
    write(original, "note.txt", "shared line\ncommon version\nlast line")
    write(original, "preserved.txt", "same content")
    base = root / "base"
    local(cli, settings, "repo-create", original, base)
    sources = {"base": str(base)}
    expected = snapshot(original)
    for stamp, side in enumerate(("local", "cloud"), start=1):
        repo, data = root / side, root / (side + "-data")
        local(cli, settings, "repo-restore", base, data)
        write(data, notebook, doc(DOC, side + " 文档内容"), stamp * 10)
        write(data, "note.txt", f"shared line\n<b>{side}</b>\nlast line", stamp * 10)
        for n in range(11):
            name = f"{side}-{n:02d}.md"
            write(data, name, f"added on {side} {n}", stamp * 10)
            expected[name] = (data / name).read_bytes()
        # Deliberately mix the two sides. The automatic suggestions cannot pass.
        selected = notebook if side == "local" else "note.txt"
        expected[selected] = (data / selected).read_bytes()
        local(cli, settings, "repo-create", data, repo, base)
        sources[side] = str(repo)
    protected = [Path(path) for path in sources.values()]
    before = list(map(fingerprint, protected))
    profile = root / "profile"
    test = root / "fixture.json"
    test.write_text(json.dumps(dict(sources, key=key)))
    env = dict(os.environ, XDG_DATA_HOME=str(profile), XDG_CONFIG_HOME=str(root / "cfg"),
               XDG_CACHE_HOME=str(root / "cache"), OBOBSANG_TEST_MERGE=str(test))
    result = subprocess.run([args.desktop.resolve()], env=env, stdout=subprocess.PIPE,
                            stderr=subprocess.STDOUT, timeout=145)
    assert key.encode() not in result.stdout, "test secret in logs"
    if result.returncode or b"desktop smoke passed" not in result.stdout:
        raise RuntimeError(result.stdout.decode(errors="replace"))
    assert list(map(fingerprint, protected)) == before, "changed an input repository"
    home, = profile.glob("*/isolated-smoke")
    output, = (home / "repositories").iterdir()
    assert len(local(cli, settings, "repo-list", output)) == 4
    local(cli, settings, "repo-restore", output, root / "readback")
    compare(root / "readback", expected)
    for path in home.rglob("*"):
        if path.is_file():
            raw = path.read_bytes()
            for value in (key, "local 文档内容", "<b>cloud</b>"):
                assert value.encode() not in raw, "plaintext in the application profile"
    print("Tauri resolved two conflicts, paged 24 changes, recovered four indexes and verified",
          len(expected), "files without changing the sources")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("desktop", type=Path)
    parser.add_argument("cli", type=Path)
    with tempfile.TemporaryDirectory(prefix="obobsang-merge-") as folder:
        run(parser.parse_args(), Path(folder))
