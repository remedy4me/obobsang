"""Use a temporary space, two bundled themes and a synthetic inert stylesheet."""
import os
from pathlib import Path
import shutil
import subprocess
import sys
import tempfile
from zipfile import ZipFile, ZIP_DEFLATED


def exercise(binary, root):
    themes = Path(__file__).resolve().parents[2] / "siyuanVIP/app/appearance/themes"
    fixture = root / "fixtures"
    fixture.mkdir()
    shutil.copytree(themes/"daylight",fixture/"daylight")
    with ZipFile(fixture/"theme.zip","w",compression=ZIP_DEFLATED) as z:
        z.write(themes/"midnight/theme.json","wrap/theme.json")
        css = (themes/"midnight/theme.css").read_text()
        z.writestr("wrap/theme.css",css + "\n:root{--untrusted:999;display:none}")
        z.writestr("wrap/theme.js","window.untrusted = true;")
    (fixture/"bad.zip").write_bytes(b"malformed")
    original = {p:p.read_bytes() for p in fixture.rglob("*") if p.is_file()}
    env = {k:v for k,v in os.environ.items() if not k.startswith("OBOBSANG_TEST_")}
    env.update(XDG_DATA_HOME=str(root/"profile"), XDG_CONFIG_HOME=str(root/"config"),
               XDG_CACHE_HOME=str(root/"cache"), OBOBSANG_PROFILE=str(root/"release-guard"))
    for step in [str(fixture),"resume"]:
        env["OBOBSANG_TEST_THEMES"] = step
        result = subprocess.run([binary],env=env,timeout=90,stdout=subprocess.PIPE,
                                stderr=subprocess.STDOUT,text=True)
        if result.returncode or "desktop smoke passed" not in result.stdout:
            raise RuntimeError(result.stdout)
        assert original == {p:p.read_bytes() for p in fixture.rglob("*") if p.is_file()}
    print("Theme import, safe projection, code highlighting, cancellation, restart and undo passed.")


if __name__ == "__main__":
    with tempfile.TemporaryDirectory(prefix="obobsang-themes-") as tmp:
        exercise(Path(sys.argv[1]).resolve(strict=True),Path(tmp))
