"""Launch two smoke windows sequentially with disposable ZIPs and a temporary database."""
import json
import os
from pathlib import Path
import sqlite3
import subprocess
import sys
import tempfile
from zipfile import ZIP_DEFLATED, ZipFile


def fixture(root, version, prefix=""):
    manifest = {"name": "test-local-pack", "version": version, "frontends": ["desktop"],
                "author": "original" if version == "1" else "<b>changed</b>",
                "displayName": {"default": "Local package smoke"}}
    script = """
const {Plugin, showMessage} = require("siyuan");
module.exports=class extends Plugin {
    async onload(){
        const n=await this.loadData("count.json") || 0;
        this.addCommand({langKey:"increment", callback:async()=>{
            await this.saveData("count.json",n+1);
            showMessage("vVERSION / "+(n+1));
        }});
    }
}""".replace("VERSION", version)
    with ZipFile(root / f"{version}.zip", "w", compression=ZIP_DEFLATED) as archive:
        archive.writestr(prefix + "plugin.json", json.dumps(manifest))
        archive.writestr(prefix + "index.js", script)
        archive.writestr(prefix + "i18n/zh_CN.json", '{"increment":"计数"}')
        archive.writestr(prefix + "unused.html", "<b>ignored</b>")


def exercise(binary, root):
    fixture(root, "1")
    fixture(root, "2", "demo/")
    (root / "bad.zip").write_bytes(b"not an archive")
    original = {file: file.read_bytes() for file in root.glob("*.zip")}
    env = {k: v for k, v in os.environ.items() if not k.startswith("OBOBSANG_TEST_")}
    env.update(XDG_DATA_HOME=str(root / "profile"), XDG_CACHE_HOME=str(root / "cache"),
               XDG_CONFIG_HOME=str(root / "config"), OBOBSANG_PROFILE=str(root / "guard"))
    for stage in [str(root), "resume"]:
        env["OBOBSANG_TEST_PLUGIN_STORE"] = stage
        result = subprocess.run([binary], env=env, timeout=90, stdout=subprocess.PIPE,
                                stderr=subprocess.STDOUT, text=True)
        if result.returncode or "desktop smoke passed" not in result.stdout:
            raise RuntimeError(result.stdout)
        db, = (root / "profile").glob("*/isolated-smoke/notes.sqlite")
        with sqlite3.connect(db.as_uri() + "?mode=ro", uri=True) as conn:
            if stage == "resume":
                for table in ("plugins", "plugin_storage", "plugin_previous"):
                    assert conn.execute(f"SELECT count(*) FROM {table}").fetchone() == (0,)
            else:
                manifest, enabled, files, backup = conn.execute(
                    "SELECT p.manifest,p.enabled,s.files,b.manifest FROM plugins p "
                    "JOIN plugin_storage s USING(name) JOIN plugin_previous b USING(name)").fetchone()
                assert not enabled and json.loads(manifest)["version"] == "2"
                assert json.loads(backup)["version"] == "1"
                assert json.loads(files) == {"count.json": "1"}
        conn.close()
        assert all(path.read_bytes() == before for path, before in original.items())
    print("Local ZIP inspection, install, replacement, restart, reversal, data and removal passed.")


if __name__ == "__main__":
    with tempfile.TemporaryDirectory(prefix="obobsang-package-") as tmp:
        exercise(Path(sys.argv[1]).resolve(strict=True), Path(tmp))
