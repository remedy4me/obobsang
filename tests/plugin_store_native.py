"""Compare synthetic local ZIPs to SiYuan's original Go package reader offline."""
import hashlib
import io
import json
import os
from pathlib import Path
import subprocess
import sys
import tempfile
from zipfile import ZipFile, ZIP_DEFLATED, ZIP_STORED

HERE = Path(__file__).resolve().parent
BASE = HERE.parents[1]


def fixture_cases(tmp):
    root = HERE.parent / "examples/panel-plugin"
    files = {p.relative_to(root).as_posix(): p.read_bytes() for p in root.rglob("*") if p.is_file()}
    wrap = lambda prefix: {prefix + k: v for k, v in files.items()}
    cases = [
        (files, True),
        (wrap("release/"), True),
        (wrap("双语示例/"), True),
        ({**files, "README.md": b"info", "assets/a.png": b"png"}, True),
        ({**files, "icon.json": b"{}"}, False),
        ({**wrap("release/"), "README.md": b"info"}, False),
        (wrap("release/package/"), False),
        ({**files, "plugin.json": b"null"}, False),
        ({**files, "i18n/other.json": b"{}", "I18N/duplicate.json": b"{}"}, False),
        ({**files, "INDEX.js": b"duplicate"}, False),
        ({**files, "../ignored": b"traversal"}, False),
        ({**files, "assets/a.": b"bad"}, False),
    ]
    class Stream(io.BytesIO):
        def seek(self, *args):
            raise io.UnsupportedOperation("non-seekable")
    stream = Stream()
    with ZipFile(stream, "w", compression=ZIP_DEFLATED) as archive:
        for k,v in files.items():
            archive.writestr(k, v)
    streaming = tmp / "signed-descriptors.zip"
    streaming.write_bytes(stream.getvalue())
    yield streaming, True
    for i, (entries, ok) in enumerate(cases):
        source = tmp / f"{i}.zip"
        with ZipFile(source, "w", compression=ZIP_DEFLATED if i % 2 else ZIP_STORED) as archive:
            archive.comment = b"local test"
            for k, v in entries.items():
                archive.writestr(k, v)
        yield source, ok


def compare(binary, tmp):
    tools = BASE / ".siyuan-dev"
    env = dict(os.environ, GOENV="off", GOFLAGS="", GOWORK="off", GOPROXY="off", GOSUMDB="off",
               GOTOOLCHAIN="local", GONOPROXY="none", GOROOT=str(tools/"go"), GOPATH=str(tools/"gopath"),
               GOMODCACHE=str(tools/"gopath/pkg/mod"), GOCACHE=str(tools/"go-cache"))
    helper = tmp / "inspect-go"
    subprocess.run([tools/"go/bin/go", "build", "-p=2", "-buildvcs=false", "-mod=readonly", "-o", helper,
                    HERE / "plugin_store_native.go"], env=env, cwd=BASE/"siyuanVIP/kernel", check=True)
    cases = dict(fixture_cases(tmp))

    def inspect(program):
        return [json.loads(line) for line in subprocess.check_output([program, *cases], cwd=tmp).splitlines()]

    for path, expected, native, local in zip(cases, cases.values(), inspect(helper), inspect(binary), strict=True):
        assert expected == (native is not None) == ("error" not in local), (path, native, local)
        if expected:
            info = local["package"]
            assert local["digest"] == hashlib.sha256(path.read_bytes()).hexdigest()
            assert native == ["plugins", info["name"], info["version"], local["digest"], local["script_bytes"], True]
    print(f"{len(cases)} ZIP fixtures agree with SiYuan InspectLocalPackageWithHash, extraction and InstallLocalPackage.")


if __name__ == "__main__":
    with tempfile.TemporaryDirectory(prefix="plugin-inspect-") as root:
        compare(Path(sys.argv[1]).resolve(strict=True), Path(root))
