"""Exercise the smoke desktop with an ephemeral Go WebDAV server, no real account.

python3 -B tests/transfers_desktop.py path/to/obobsang path/to/obobsang-cli
"""
import argparse
import json
import os
from pathlib import Path
import secrets
import subprocess
import tempfile

from webdav_compat import WORKSPACE, build, config, server, local, native, compare

BOX = "20261027110000-box0001"
DOC = "20261027110100-doc0001"


def seed(folder):
    doc = {"ID": DOC, "Type": "NodeDocument", "Spec": "2",
           "Properties": {"id": DOC, "title": "传输 🌱", "type": "doc"},
           "Children": [{"Type": "NodeParagraph", "ID": "20261027110200-par0001",
                         "Children": [{"Type": "NodeText", "Data": "obobsang 本地往返"}]}]}
    files = {
        BOX + "/.siyuan/conf.json": b'{"name":"Test","closed":false}',
        BOX + "/" + DOC + ".sy": json.dumps(doc, ensure_ascii=False).encode(),
        BOX + "/assets/data.bin": secrets.token_bytes(32000),
    }
    for name, data in files.items():
        path = folder / name
        path.parent.mkdir(exist_ok=True, parents=True)
        path.write_bytes(data)
    return files


def run(args, root):
    source = root / "private-source"
    before = seed(source)
    settings = config()
    binary = args.go_server.resolve() if args.go_server else build(root, args)
    cli = args.cli.resolve()
    repo = root / "local-repository"
    local(cli, settings, "repo-create", source, repo)
    master = secrets.token_urlsafe(27)
    profile = root / "profile"
    with server(binary, root, settings) as cloud:
        test = root / "fixture.json"
        test.write_text(json.dumps(dict(settings, source=str(source), book=BOX, repo=str(repo), master=master)))
        env = dict(os.environ, XDG_DATA_HOME=str(profile), XDG_CONFIG_HOME=str(root / "cfg"),
                   XDG_CACHE_HOME=str(root / "cache"), OBOBSANG_TEST_TRANSFERS=str(test))
        launched = subprocess.run([args.desktop.resolve()], env=env, stdout=subprocess.PIPE,
                                  stderr=subprocess.STDOUT, timeout=160)
        sensitive = [settings[k] for k in ("key", "username", "password")] + [master]
        assert all(value.encode() not in launched.stdout for value in sensitive), "credential in log"
        if launched.returncode or b"desktop smoke passed" not in launched.stdout:
            raise RuntimeError(launched.stdout.decode(errors="replace"))
        assert (cloud / "refs/latest").read_bytes() == (repo / "refs/latest").read_bytes()
        assert not (cloud / "lock-sync").exists()
        assert not (root / "storage/not-the-target").exists()
        native(binary, settings, root / "readback", "pull")
        compare(root / "readback/data", before)
    compare(source, before)
    base, = profile.glob("*/isolated-smoke")
    received, = (base / "repositories").iterdir()
    local(cli, settings, "repo-restore", received, root / "check-download")
    compare(root / "check-download", before)
    plain, = (base / "restored").iterdir()
    encrypted, = (base / "encrypted").iterdir()
    for name, data in before.items():
        if not name.endswith("conf.json"):
            assert (plain / name).read_bytes() == data
            assert data not in (encrypted / name).read_bytes()
    for path in base.glob("notes.sqlite*"):
        raw = path.read_bytes()
        assert all(value.encode() not in raw for value in sensitive), "credential in note database"
    print("Verified desktop WebDAV checks, cancel, upload, conflict, download, Go readback and notebook conversion")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("desktop", type=Path)
    parser.add_argument("cli", type=Path)
    parser.add_argument("--go-server", type=Path)
    parser.add_argument("--kernel", type=Path, default=WORKSPACE / "siyuanVIP/kernel")
    parser.add_argument("--toolchain", type=Path, default=WORKSPACE / ".siyuan-dev")
    with tempfile.TemporaryDirectory(prefix="obobsang-transfer-") as folder:
        run(parser.parse_args(), Path(folder))
