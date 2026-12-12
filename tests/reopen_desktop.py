"""Exercise opt-in restart and explicit launch priority in an isolated smoke profile."""
import json
import os
from pathlib import Path
import subprocess
import sys
import tempfile

from spaces_desktop import seed, tree


def run(binary, root):
    source = root / "私密思源目录"
    link = seed(source)
    second, = source.glob("data/*/*page002.sy")
    doc = json.loads(second.read_text())
    doc["Properties"]["title"] = "继续阅读"
    for i in range(3, 123):
        doc["Children"].append({"ID": f"20261207004336-para{i:03}", "Type": "NodeParagraph",
                                "Children": [{"Type": "NodeText", "Data": f"Line {i}"}]})
    second.write_text(json.dumps(doc))
    original = tree(source)
    profile = root / "xdg/io.github.remedy4me.obobsang/isolated-smoke"
    config = profile / "startup.json"
    env = {k: v for k, v in os.environ.items() if not k.startswith("OBOBSANG_TEST_")}
    env.update(XDG_DATA_HOME=str(root / "xdg"), XDG_CONFIG_HOME=str(root / "config"),
               XDG_CACHE_HOME=str(root / "cache"), OBOBSANG_PROFILE=str(root / "release-guard"))

    def phase(name, *args):
        result = subprocess.run([binary, *args], env=dict(env, OBOBSANG_TEST_REOPEN=name), timeout=45,
                                stdin=subprocess.DEVNULL, text=True, stdout=subprocess.PIPE,
                                stderr=subprocess.STDOUT, errors="replace")
        assert result.returncode == 0 and "desktop smoke passed" in result.stdout, (name, result.stdout)
        raw = config.read_text()
        for text in [str(root), source.name, "私密标题", "仅保存在数据库中的正文", "继续阅读", "先预览"]:
            assert text not in raw, text
        print("reopen", name, "verified", flush=True)
        return json.loads(raw)

    assert phase("default")["slots"]["default"]["position"]["top"] == 440
    prefs = phase("linked", "--workspace", source)
    linked = prefs["last"]["id"]
    assert len(linked) == 64 and prefs["slots"][linked]["position"]["top"] == 620
    offline = root / "offline"
    source.rename(offline)
    phase("auto")
    phase("override", "--space-id=default")
    # A deliberate offline switch updates the last library without consulting the source.
    phase("auto", "--space-id", linked)
    path = root / "先预览.md"
    path.write_text("# File preview\n")
    prefs = phase("file", "--open", path)
    assert prefs["slots"]["default"]["position"]["top"] == 440 and prefs["last"]["id"] == linked
    phase("auto", "--open")
    phase("link", "--space-id", linked, "--open", link)
    folder = profile / "spaces" / linked
    moved = root / "moved"
    folder.rename(moved)
    assert phase("fallback")["last"]["id"] == linked
    assert not folder.exists()
    moved.rename(folder)
    reset = phase("reset", "--space-id=default")
    assert reset["last"] is None and "default" not in reset["slots"]
    phase("disabled")
    assert tree(offline) == original and not source.exists()


if __name__ == "__main__":
    with tempfile.TemporaryDirectory(prefix="obobsang-reopen-") as work:
        run(Path(sys.argv[1]).resolve(), Path(work))
