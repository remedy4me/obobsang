"""Round-trip a temporary SiYuan OCR cache through Rust and the original kernel.

Run python3 tests/ocr_compat.py with Cargo on PATH. Both builds run offline.
No installed SiYuan instance, OCR provider or personal workspace is required.
"""

import argparse
import os
from pathlib import Path
import subprocess
import tempfile

HERE = Path(__file__).resolve().parent
WORKSPACE = HERE.parents[1]


def build_go(directory, kernel, toolchain):
    env = dict(os.environ, GOENV="off", GOFLAGS="", GOWORK="off", GOPROXY="off",
               GOSUMDB="off", GOTOOLCHAIN="local", GONOPROXY="none")
    go = "go"
    if toolchain:
        go = toolchain / "go/bin/go"
        env.update(GOROOT=str(toolchain / "go"), GOPATH=str(toolchain / "gopath"),
                   GOMODCACHE=str(toolchain / "gopath/pkg/mod"),
                   GOCACHE=str(toolchain / "go-cache"))
    helper = directory / "ocr-compat"
    subprocess.run([go, "build", "-buildvcs=false", "-mod=readonly", "-o", helper,
                    HERE / "ocr_compat.go"], cwd=kernel, env=env, check=True)
    return helper


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--kernel", type=Path, default=WORKSPACE / "siyuanVIP/kernel")
    default = WORKSPACE / ".siyuan-dev"
    parser.add_argument("--toolchain", type=Path, default=default if default.is_dir() else None,
                        help="local directory containing go/, go-cache/ and gopath/")
    args = parser.parse_args()
    with tempfile.TemporaryDirectory(prefix="obobsang-ocr-") as tmp:
        root = Path(tmp).resolve()
        helper = build_go(root, args.kernel, args.toolchain.resolve() if args.toolchain else None)
        subprocess.run([helper, "seed", root], cwd=root, check=True)
        subprocess.run(["cargo", "run", "--offline", "--locked", "--no-default-features",
                        "--example", "ocr_interop", "--", root], cwd=HERE.parent, check=True)
        subprocess.run([helper, "verify", root], cwd=root, check=True)
        subprocess.run([helper, "cold", root], cwd=root, check=True)
        print("SiYuan reopened the original OCR snapshot and both independent Rust edits.")


if __name__ == "__main__":
    main()
