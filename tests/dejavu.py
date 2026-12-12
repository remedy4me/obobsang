"""Offline, disposable Go DejaVu <-> obobsang-cli repository interop checks."""

import argparse
import base64
import hashlib
import json
import os
from pathlib import Path
import shutil
import subprocess
import tempfile

HERE = Path(__file__).resolve().parent
WORKSPACE = HERE.parents[1]


def build_go(directory, kernel, toolchain):
    # Copy only the module manifests. No build tools run inside the original tree.
    for name in ("go.mod", "go.sum"):
        shutil.copyfile(kernel / name, directory / name)
    go = "go"
    env = dict(os.environ, GOENV="off", GOFLAGS="", GOWORK="off", GOPROXY="off",
               GOSUMDB="off", GOTOOLCHAIN="local", GONOPROXY="none")
    if toolchain:
        go = toolchain / "go/bin/go"
        env.update(GOROOT=str(toolchain / "go"), GOPATH=str(toolchain / "gopath"),
                   GOMODCACHE=str(toolchain / "gopath/pkg/mod"),
                   GOCACHE=str(toolchain / "go-cache"))
    binary = directory / "dejavu-fixture"
    subprocess.run([go, "build", "-mod=readonly", "-o", binary, HERE / "dejavu.go"],
                   cwd=directory, env=env, check=True)
    return binary


def fixture(data, large):
    book = "20240801000000-abcdefg"
    doc = "20240802000000-hijklmn"
    files = {
        f"{book}/.siyuan/conf.json": json.dumps({"name": "本地互通测试"}).encode(),
        f"{book}/{doc}.sy": json.dumps({
            "Type": "NodeDocument", "Spec": "2", "ID": doc,
            "Properties": {"id": doc, "title": "加密测试 🌱"}, "Children": [],
        }, ensure_ascii=False).encode(),
        "assets/空文件.txt": b"",
        "assets/binary.dat": bytes(range(256)),
        "assets/duplicate.dat": bytes(range(256)),
    }
    if large:
        files["assets/跨分片.dat"] = hashlib.shake_256(b"dejavu").digest(9 * 1024 * 1024 + 37)
    for name, content in files.items():
        path = data / name
        path.parent.mkdir(exist_ok=True, parents=True)
        path.write_bytes(content)
    return files


def compare(folder, expected):
    paths = {path.relative_to(folder).as_posix() for path in folder.rglob("*") if path.is_file()}
    if paths != set(expected):
        raise AssertionError(f"unexpected or missing files: {paths ^ set(expected)}")
    for name, content in expected.items():
        if (folder / name).read_bytes() != content:
            raise AssertionError(f"changed bytes in {name}")


def check(folder, go, cli, password, large):
    data = folder / "data"
    generated = folder / "from-go"
    expected = fixture(data, large)
    line = password + b"\n"

    def run(*args):
        subprocess.run(args, input=line, check=True, cwd=folder)

    run(go, "create", data, generated)
    original = folder / "restored-by-go"
    run(go, "restore", original, generated)
    compare(original, expected)
    if cli:
        restored = folder / "restored-by-rust"
        run(cli, "repo-restore", generated, restored)
        compare(restored, expected)
        exported = folder / "from-rust"
        run(cli, "repo-create", restored, exported)
        reopened = folder / "go-reads-rust"
        run(go, "restore", reopened, exported)
        compare(reopened, expected)
    mode = "Go -> Rust -> Go" if cli else "Go -> Go"
    print(f"{mode} passed for {len(expected)} files, {sum(map(len, expected.values()))} bytes")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("cli", nargs="?", type=Path, help="path to obobsang-cli")
    parser.add_argument("--go-only", action="store_true", help="verify Go fixtures only")
    parser.add_argument("--kernel", type=Path, default=WORKSPACE / "siyuanVIP/kernel")
    default = WORKSPACE / ".siyuan-dev"
    parser.add_argument("--toolchain", type=Path, default=default if default.is_dir() else None,
                        help="local directory containing go/, go-cache/ and gopath/")
    args = parser.parse_args()
    if bool(args.cli) == args.go_only:
        parser.error("specify the CLI path or --go-only")
    with tempfile.TemporaryDirectory(prefix="obobsang-dejavu-") as tmp:
        root = Path(tmp)
        go = build_go(root, args.kernel, args.toolchain.resolve() if args.toolchain else None)
        for index, password in enumerate(["互通测试 🌱".encode(), base64.b64encode(bytes(range(32)))]):
            folder = root / str(index)
            folder.mkdir()
            check(folder, go, args.cli.resolve() if args.cli else None, password, index == 0)


if __name__ == "__main__":
    main()
