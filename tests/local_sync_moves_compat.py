"""Validate moved, renamed and recycled documents with an isolated upstream kernel."""
import json
from pathlib import Path
import shutil
import subprocess
import tempfile

from local_sync_compat import ROOT, files, check_kernel


def main():
    with tempfile.TemporaryDirectory(prefix="obobsang-paths-") as tmp:
        folder = Path(tmp) / "run"
        ids = json.loads(subprocess.check_output(
            ["cargo", "run", "--offline", "--locked", "--no-default-features", "--example",
             "local_sync_moves", "--", folder], cwd=ROOT))
        assert files(folder / "source/initial") == files(folder / "snapshot")
        assert files(folder / "source/data") == files(folder / "expected")
        assert len(list((folder / "snapshot").rglob("*.sy"))) == 5
        assert len(list((folder / "workspace/data").rglob("*.sy"))) == 4
        print("Verified separate source, snapshot and recycled document.", flush=True)
        app = folder / "app"
        for sub in ("appearance", "stage", "guide"):
            shutil.copytree(ROOT.parent / "siyuanVIP/app" / sub, app / sub)
        check_kernel(folder, app, ROOT.parent / ".siyuan-dev/SiYuan-Kernel", ids, 0)


if __name__ == "__main__":
    main()
