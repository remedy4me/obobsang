"""用独立的临时工作空间验证原版思源内核对导出文件的读取。"""
import argparse
import json
import re
import subprocess
import tempfile
import time
import urllib.error
import urllib.request
from pathlib import Path

parser = argparse.ArgumentParser()
parser.add_argument("app", type=Path)
parser.add_argument("kernel", type=Path)
parser.add_argument("--port", type=int, default=6917)
args = parser.parse_args()
app = args.app.resolve()
kernel = args.kernel.resolve()
base = f"http://127.0.0.1:{args.port}"

def post(endpoint, **values):
    request = urllib.request.Request(base + "/api/" + endpoint, json.dumps(values).encode(),
                                     {"Content-Type": "application/json"})
    with urllib.request.urlopen(request, timeout=5) as response:
        payload = json.load(response)
    assert payload["code"] == 0, payload
    return payload["data"]

def table_rows(table):
    return [[cell.strip() for cell in line.strip()[1:-1].split("|")]
            for line in table.splitlines() if line.strip().startswith("|") and line.strip().endswith("|")]

def check(folder, guide):
    home, workspace = folder / "home", folder / "workspace"
    home.mkdir()
    workspace.mkdir()
    cmd = ["cargo", "run", "--locked", "--no-default-features", "--example", "interop",
           "--", str(workspace / "data")]
    if guide:
        cmd.append(str(app / "guide"))
    ids = json.loads(subprocess.check_output(cmd))
    # A slash in a title must never introduce a new folder or change the ID.
    titled, = (workspace / "data").glob(f'*/{ids["titled"]}.sy')
    data = json.loads(titled.read_text())
    assert data["Spec"] == "6", data["Spec"]
    assert data["Properties"]["title"] == "计划 / A &amp; B &lt;测试&gt;", data["Properties"]
    log = folder / "kernel.log"
    with log.open("wb") as stream:
        process = subprocess.Popen([str(kernel), "serve", "--mode=dev", "--fixed-port=false",
                                    f"--port={args.port}", f"--home-dir={home}",
                                    f"--workspace={workspace}", f"--wd={app}"],
                                   cwd=app, stdout=stream, stderr=subprocess.STDOUT)
        try:
            for _ in range(180):
                assert process.poll() is None, "内核启动失败"
                try:
                    if post("system/bootProgress")["progress"] == 100:
                        break
                except urllib.error.URLError:
                    pass
                time.sleep(0.5)
            else:
                raise TimeoutError("等待启动超时")
            books = post("notebook/lsNotebooks")["notebooks"]
            assert len(books) >= (5 if guide else 1)
            info = post("block/getBlockInfo", id=ids["child"])
            assert info["path"] == f'/{ids["parent"]}/{ids["child"]}.sy'
            title_info = post("block/getBlockInfo", id=ids["titled"])
            assert title_info["path"] == f'/{ids["titled"]}.sy', title_info
            title_attrs = post("attr/getBlockAttrs", id=ids["titled"])
            assert title_attrs["title"] == "计划 / A & B <测试>", title_attrs
            target = post("block/getBlockKramdown", id=ids["target"])["kramdown"]
            assert "## obobsang-heading" in target
            child = post("block/getBlockKramdown", id=ids["child"])["kramdown"]
            assert "obobsang-body" in child and f'(({ids["target"]} "obobsang-anchor"))' in child
            attrs = post("attr/getBlockAttrs", id=ids["daily"])
            assert attrs["custom-dailynote-20240229"] == "20240229", attrs
            assert attrs["bookmark"] == "obobsang-mark", attrs
            assert attrs["alias"] == "first,second" and attrs["custom-state"] == "ready", attrs
            md = post("block/getBlockKramdown", id=ids["markdown"])["kramdown"]
            for expected in ("## native-heading", "**native-bold**", "[ ] native-task", "[X] native-open",
                             f'(({ids["target"]} "anchor"))', "[site](https://example.org/)", "```rust", "let x = 42;", "native-cell"):
                assert expected in md, (expected, md)
            # Query the original block ID to verify the kernel still indexes the edited table.
            table = post("block/getBlockKramdown", id=ids["table"])["kramdown"]
            rows = table_rows(table)
            assert len(rows) == 4 and rows[0] == ["名称", "right"], table
            assert len(rows[1]) == 2 and re.fullmatch(r":-+:", rows[1][0]) and re.fullmatch(r"-+:", rows[1][1]), table
            assert rows[2:] == [["新条目", "42"], ["native-cell", "456"]], table
            assert "obsolete" not in md and "新条目" in md, md
            created = post("block/getBlockKramdown", id=ids["created_table"])["kramdown"]
            rows = table_rows(created)
            assert len(rows) == 3 and rows[0] == ["列 1", "列 3"] and rows[2] == ["", "新增列"], created
            diary = post("block/getBlockKramdown", id=ids["daily"])["kramdown"]
            assert "#obobsang-tag#" in diary and "**bold**" in diary, diary
            if guide:
                files = sorted((workspace / "data/storage/av").glob("*.json"))
                assert len(files) >= 20
                for file in files:
                    av = post("av/getAttributeView", id=file.stem)
                    assert file.stem in json.dumps(av), file
                    if file.stem == "20240208155809-en6nazm":
                        assert "obobsang-author" in json.dumps(av)
                        assert "obobsang-new-author" in json.dumps(av)
                        assert "obobsang-renamed-view" in json.dumps(av)
            text = log.read_text(errors="replace")
            assert "parse attribute view" not in text
            print(f"guide={guide}, kernel={post('system/version')}, books={len(books)}, hierarchy, heading, reference, diary, bookmark, tag, attributes, Markdown, task edits, table edits and slash titles passed")
        finally:
            process.terminate()
            process.wait(timeout=20)

for include_guide in [False, True]:
    with tempfile.TemporaryDirectory() as tmp:
        check(Path(tmp), include_guide)
