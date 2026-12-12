"""Run the smoke binary in a disposable profile with two linked documents."""
import json
import os
from pathlib import Path
import subprocess
import sys
import tempfile

from spaces_desktop import seed, tree, notes


def exercise(binary, root):
    source = root / "导航样本"
    seed(source)
    for n in (1, 2):
        file, = source.glob(f"data/*/*page00{n}.sy")
        page = json.loads(file.read_text())
        if n == 1:
            for i in (1, 2):
                page["Children"][0]["Children"].append({
                    "Type": "NodeTextMark", "TextMarkType": "block-ref",
                    "TextMarkBlockRefID": f"20261207004436-line{i}95",
                    "TextMarkBlockRefSubtype": "s",
                    "TextMarkTextContent": "本篇末尾" if i == 1 else "另一篇末尾"})
        for i in range(100):
            page["Children"].append({
                "Type": "NodeParagraph", "ID": f"20261207004436-line{n}{i:02}",
                "Children": [{"Type": "NodeText", "Data": f"Paragraph {n} / {i}"}]})
        file.write_text(json.dumps(page))
    before = tree(source)
    env = {k: v for k, v in os.environ.items() if not k.startswith("OBOBSANG_TEST_")}
    env.update(XDG_DATA_HOME=str(root / "xdg"), XDG_CONFIG_HOME=str(root / "config"),
               XDG_CACHE_HOME=str(root / "cache"), OBOBSANG_PROFILE=str(root / "release-guard"))

    def phase(mode, *args):
        result = subprocess.run([binary, *args], env=dict(env, OBOBSANG_TEST_DOCK=mode), timeout=90,
                                stdin=subprocess.DEVNULL, stdout=subprocess.PIPE, text=True,
                                stderr=subprocess.STDOUT, errors="replace")
        assert result.returncode == 0 and "desktop smoke passed" in result.stdout, result.stdout
        print("Dock navigation passed", mode, flush=True)

    phase(str(source))
    db, = (root / "xdg").glob("*/isolated-smoke/notes.sqlite")
    result = notes(db)
    assert result["另一窗口"] == "已另存"
    assert result["<b>草稿</b>（副本）"] == "冲突草稿，保留编辑"
    assert "后台更新" not in result
    phase("launch", "--open", "siyuan://blocks/20261207004436-line195")
    assert tree(source) == before


if __name__ == "__main__":
    with tempfile.TemporaryDirectory(prefix="obobsang-dock-") as folder:
        exercise(Path(sys.argv[1]).resolve(strict=True), Path(folder))
