"""Run with python3 tests/table_span_compat.py. Uses disposable workspace copies only."""
import argparse
import json
import shutil
import subprocess
import sys
import tempfile
from pathlib import Path

sys.dont_write_bytecode = True
from api_native import BOX, ROOT, kernel_api, post

FIXTURES = ROOT / "tests/fixtures"
SOURCE = json.loads((FIXTURES / "rich-table.sy").read_bytes())
TABLE = json.loads((FIXTURES / "table-spans.sy").read_bytes())
SOURCE["Children"].append(TABLE)
PATH = Path(BOX) / (SOURCE["ID"] + ".sy")
RICH = SOURCE["Children"][1]["ID"]
STAGES = {"merged": 2, "expanded": 3, "moved": 2, "split": 1}


def check(root, stage, native):
    _, rich, table = root["Children"]
    assert rich["ID"] == RICH and table["ID"] == TABLE["ID"]
    assert table["Properties"]["custom-version"] == "keep"
    if native:
        for block in (rich, table):
            assert block["Properties"]["custom-native"] == stage
    cell = rich["Children"][1]["Children"][0]
    assert cell.get("Properties", {}).get("colspan", "1") == ("1" if stage == "split" else "2")
    original = SOURCE["Children"][1]["Children"][1]["Children"][0]
    content = original["TableCellRich"]["content"].replace("第一项", "新条目🌱").replace("引用", "新引述")
    assert cell["TableCellRich"]["content"] == content, cell
    assert cell["Children"][1]["TextMarkTextContent"] == "新条目🌱", cell
    assert cell["Children"][6]["Data"] == "新引述", cell
    size = STAGES[stage]
    width = 4 if stage == "expanded" else 3
    rows = table["Children"][1:]
    assert len(rows) == width and all(len(row["Children"]) == width for row in rows)
    anchor = rows[0]["Children"][0]
    assert "red" in anchor["Properties"]["style"]
    for attr in ("rowspan", "colspan"):
        assert anchor["Properties"].get(attr, "1") == str(size), anchor
    nodes = [n for n in anchor["Children"] if n["Type"] != "NodeKramdownSpanIAL"]
    assert all(n["Data"] in ("br", "<br />") for n in nodes if n["Type"] == "NodeBr")
    assert ["<br />" if node["Type"] == "NodeBr" else node.get("Data", node.get("TextMarkTextContent")) for node in nodes] == [
        "首格", "粗体 &amp; 测试", "<br />", "上右", "<br />", "下左", "<br />", "末格"], nodes
    assert nodes[1]["TextMarkType"] == "strong" and nodes[-1]["TextMarkType"] == "em"
    for y, row in enumerate(rows):
        for x, cell in enumerate(row["Children"]):
            hidden = x < size and y < size and x + y > 0
            assert (cell.get("Properties", {}).get("class") == "fn__none") == hidden, cell
            if hidden:
                assert all(n["Type"] == "NodeKramdownSpanIAL" for n in cell.get("Children", []))
    if stage == "split":
        assert rows[1]["Children"][1]["Children"][0]["Data"] == "拆分后"


def kernel_check(base, stage):
    def api(endpoint, **body):
        payload = post(base, endpoint, body)
        assert payload["code"] == 0, (stage, endpoint, payload)
        return payload["data"]

    dom = api("block/getBlockDOM", id=TABLE["ID"])["dom"]
    assert "粗体 &amp; 测试" in dom and "末格" in dom, dom
    size = STAGES[stage]
    if size > 1:
        assert f'rowspan="{size}"' in dom and f'colspan="{size}"' in dom, dom
        assert dom.count("fn__none") >= size * size - 1, dom
    rich = api("block/getBlockDOM", id=RICH)["dom"]
    assert all(part in rich for part in ('data-sy-table-cell-rich', '新条目🌱', '新引述', 'language-go', 'x^2')), rich
    # Reserialize real editor DOM as well as forcing native attribute saves.
    for key, rendered in ((RICH, rich), (TABLE["ID"], dom)):
        api("block/updateBlock", id=key, dataType="dom", data=rendered)
        api("sqlite/flushTransaction")
        api("attr/setBlockAttrs", id=key, attrs={"custom-native": stage})
        api("sqlite/flushTransaction")
        assert api("attr/getBlockAttrs", id=key)["custom-native"] == stage


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--app", type=Path, default=ROOT.parent / "siyuanVIP/app")
    parser.add_argument("--kernel", type=Path, default=ROOT.parent / ".siyuan-dev/SiYuan-Kernel")
    args = parser.parse_args()
    cargo = ["cargo", "run", "--locked", "--offline", "--no-default-features",
             "--example", "table_span_interop", "--"]
    with tempfile.TemporaryDirectory(dir=ROOT, prefix=".table-") as work:
        tmp = Path(work)
        data, exports = tmp / "source", tmp / "exports"
        conf = data / BOX / ".siyuan"
        conf.mkdir(parents=True)
        (conf / "conf.json").write_text(json.dumps({"name": "普通表格", "closed": False}))
        before = json.dumps(SOURCE, ensure_ascii=False).encode()
        (data / PATH).write_bytes(before)
        subprocess.run([*cargo, data, exports], cwd=ROOT, check=True)
        assert (data / PATH).read_bytes() == before
        saved = []
        for stage in STAGES:
            with tempfile.TemporaryDirectory(dir=tmp) as folder:
                folder = Path(folder)
                copy = folder / "workspace/data"
                shutil.copytree(exports / stage, copy)
                check(json.loads((copy / PATH).read_bytes()), stage, False)
                with kernel_api(folder, args.app, args.kernel.resolve()) as base:
                    kernel_check(base, stage)
                check(json.loads((copy / PATH).read_bytes()), stage, True)
                saved.append(tmp / stage)
                shutil.copytree(copy / BOX, saved[-1] / BOX)
                print(f"{stage}: native table and rich source read/write verified")
        docs = json.loads(subprocess.check_output([*cargo, "--readback", *saved], cwd=ROOT))
        for stage, root in zip(STAGES, docs, strict=True):
            check(root, stage, True)
        print("Reimported all native saves.")


if __name__ == "__main__":
    main()
