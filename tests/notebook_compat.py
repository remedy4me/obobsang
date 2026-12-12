"""Create, rename, move and reimport notebooks using a disposable SiYuan kernel."""

import argparse
import html
import json
from pathlib import Path
import shutil
import subprocess
import sys
import tempfile
import time

sys.dont_write_bytecode = True
from api_native import BOX, ROOT, kernel_api, post
from av_choices_compat import BOOK as GUIDE

CONF = Path(".siyuan/conf.json")
TITLES = ["待读资料", "阅读摘录", "留在原本"]
PATHS = ["/待读资料", "/待读资料/阅读摘录", "/留在原本"]
GUIDE_DOC = Path(GUIDE) / f"{GUIDE}.sy"
GUIDE_META = Path(GUIDE) / ".siyuan/boxDoc.json"
GUIDE_NAME = "指南 & 笔记 📚"


def api(base, route, **body):
    response = post(base, route, body)
    if response["code"] != 0:
        raise AssertionError((route, body, response))
    return response["data"]


def ready(base, box):
    for _ in range(200):
        result = api(base, "notebook/getNotebookConf", notebook=box)
        if result["documentCapabilities"]["indexState"] == "ready":
            return result["conf"]
        time.sleep(0.05)
    raise TimeoutError(f"Notebook {box} did not finish indexing")


def files(path):
    return {p.relative_to(path): p.read_bytes() for p in path.rglob("*") if p.is_file()}


def configs(data):
    return {p.parent.parent.name: json.loads(p.read_bytes()) for p in data.glob("*/.siyuan/conf.json")}


def create(base, name):
    return api(base, "notebook/createNotebook", name=name)["notebook"]


def copy_notebooks(data, target, listing):
    for item in listing["notebooks"]:
        shutil.copytree(data / item["id"], target / item["id"])


def inspect(base, data):
    listing = api(base, "notebook/lsNotebooks")
    assert not listing["boxDocEnabled"]
    metadata = configs(data)
    assert set(metadata) == {item["id"] for item in listing["notebooks"]}
    tree, summaries = {}, []
    for item in listing["notebooks"]:
        box = item["id"]
        conf = ready(base, box)
        for key in ("name", "icon", "sort", "sortMode", "closed", "encrypted"):
            assert item[key] == conf[key] == metadata[box][key], (box, key)
        for key, value in conf.items():
            if key in metadata[box]:
                assert metadata[box][key] == value, (box, key, metadata[box][key], value)
        docs = {}
        for file in (data / box).rglob("*.sy"):
            root = json.loads(file.read_bytes())
            doc = root["ID"]
            path = "/" + file.relative_to(data / box).as_posix()
            info = api(base, "block/getBlockInfo", id=doc)
            assert info["box"] == box and info["path"] == path and info["rootID"] == doc, info
            title = root["Properties"]["title"]
            assert info["rootTitle"] == title
            docs[doc] = {"title": title, "parent": None if file.parent.name == box else file.parent.name}
        info = api(base, "notebook/getNotebookInfo", notebook=box)["boxInfo"]
        # getNotebookInfo HTML-escapes names; lsNotebooks and conf preserve them.
        assert info["docCount"] == len(docs) and info["name"] == html.escape(item["name"]), info
        summaries.append({key: info[key] for key in ("id", "name", "docCount")})
        tree[item["name"]] = docs
    return {"notebooks": listing["notebooks"], "tree": tree, "summaries": summaries}


def native_fixture(folder, args, source):
    data = folder / "workspace/data"
    conf = data / BOX / CONF
    conf.parent.mkdir(parents=True)
    # A seed notebook avoids automatic guide import. Its unknown property is
    # deliberately retained across native reordering and Rust renaming.
    conf.write_text(json.dumps({"name": "校验本", "sort": 8, "closed": False, "icon": "1f4d4",
                                "dailyNoteTemplatePath": "/templates/随记.md",
                                "customConfig": {"keep": True}}), encoding="utf-8")
    with kernel_api(folder, args.app, args.kernel) as base:
        draft = create(base, "  原版\t草稿  ")
        assert draft["name"] == "原版草稿"
        original = draft["id"]
        empty = create(base, "思源空本")["id"]
        api(base, "notebook/renameNotebook", notebook=original, name="原版书架 📚")
        api(base, "notebook/setNotebookIcon", notebook=original, icon="1f4da")
        api(base, "notebook/changeSortNotebook", notebooks=[original, BOX, empty])
        ready(base, original)
        ids = [api(base, "filetree/createDocWithMd", notebook=original, path=path,
                   markdown="**原始正文** " + title) for path, title in zip(PATHS, TITLES, strict=True)]
        api(base, "sqlite/flushTransaction")
        before = inspect(base, data)
        assert [b["id"] for b in before["notebooks"]] == [original, BOX, empty]
        assert [b["sort"] for b in before["notebooks"]] == [1, 2, 3]
        assert before["notebooks"][0]["icon"] == "1f4da"
        assert before["tree"]["思源空本"] == {}
        assert configs(data)[BOX]["customConfig"] == {"keep": True}
        copy_notebooks(data, source, before)
        return before, original, empty, ids


def run_rust(source, output, *mode):
    output.mkdir()
    return json.loads(subprocess.check_output([
        "cargo", "run", "--locked", "--offline", "--no-default-features",
        "--example", "notebook_interop", "--", source, output,
        *mode], cwd=ROOT))


def compare_configs(source, current, original, empty):
    before, after = configs(source), configs(current)
    assert len(before) == 3 and len(after) == 5
    assert after[original] == dict(before[original], name="书架 · 已改名")
    assert after[BOX] == dict(before[BOX], name="存档 & 检查")
    assert (current / empty / CONF).read_bytes() == (source / empty / CONF).read_bytes()
    by_name = {conf["name"]: box for box, conf in after.items()}
    for rank, name in enumerate(("中文工作本 🌿", "中文空本"), start=4):
        box = by_name[name]
        assert box not in before
        assert after[box] == dict(before[empty], name=name, sort=rank), (name, before[empty], after[box])
    return by_name["中文工作本 🌿"]


def check_docs(base, ids, root, original, destination):
    parent, child, retained = ids
    for doc, box, path, label, body in [
        (root, destination, f"/{root}.sy", "/整理目录", "从新本创建的正文"),
        (parent, destination, f"/{root}/{parent}.sy", "/整理目录/待读资料", TITLES[0]),
        (child, destination, f"/{root}/{parent}/{child}.sy", "/整理目录/待读资料/阅读摘录", TITLES[1]),
        (retained, original, f"/{retained}.sy", "/留在原本", TITLES[2]),
    ]:
        actual = api(base, "filetree/getHPathByPath", notebook=box, path=path)
        assert actual == label, (actual, label)
        markdown = api(base, "block/getBlockKramdown", id=doc)["kramdown"]
        assert body in markdown and (doc == root or "**原始正文**" in markdown), markdown


def reopen(folder, args, source, receipt, original, destination, ids, returned):
    data = folder / "workspace/data"
    shutil.copytree(source, data)
    with kernel_api(folder, args.app, args.kernel) as base:
        opened = inspect(base, data)
        assert opened == receipt["after"], (opened, receipt["after"])
        assert opened["tree"]["中文空本"] == {}
        check_docs(base, ids, receipt["root"], original, destination)
        api(base, "notebook/renameNotebook", notebook=destination, name="思源再次改名 🌿")
        extra = create(base, "回流新本")["id"]
        api(base, "notebook/setNotebookIcon", notebook=extra, icon="1f4d6")
        back = inspect(base, data)
        assert back["tree"]["思源再次改名 🌿"] == opened["tree"]["中文工作本 🌿"]
        assert back["tree"]["回流新本"] == {}
        copy_notebooks(data, returned, back)
        return opened, back


def standalone(folder, args, source):
    data = folder / "workspace/data"
    shutil.copytree(source, data)
    with kernel_api(folder, args.app, args.kernel) as base:
        listing = api(base, "notebook/lsNotebooks")["notebooks"]
        assert [b["name"] for b in listing] == ["本地独立本"]
        assert ready(base, listing[0]["id"])["name"] == "本地独立本"
        return listing


def box_doc_state(base, paragraph, name, enabled):
    listing = api(base, "notebook/lsNotebooks")
    assert listing["boxDocEnabled"] is enabled
    book, = listing["notebooks"]
    assert book["id"] == GUIDE and book["name"] == name
    assert ready(base, GUIDE)["name"] == name
    title = api(base, "block/getDocTitle", id=GUIDE)
    assert title["id"] == title["notebook"] == GUIDE
    assert title["format"] == "plain" and title["text"] == name
    info = api(base, "block/getBlockInfo", id=GUIDE)
    assert info["box"] == info["rootID"] == GUIDE and info["rootTitle"] == name
    assert info["path"] == f"/{GUIDE}.sy"
    attrs = api(base, "attr/getBlockAttrs", id=GUIDE)
    assert attrs["custom-hidden"] == "true" and attrs["title"] == name
    body = api(base, "block/getBlockKramdown", id=paragraph)["kramdown"]
    return {"enabled": enabled, "book": book, "root": info, "title": title["text"], "body": body}


def box_doc_sample(root, args):
    # Copy just the guide's native box document and the document it references.
    source = root / "guide-source"
    guide = args.app / "guide"
    doc = json.loads((guide / GUIDE_DOC).read_bytes())
    paragraph = doc["Children"][0]
    target = next(c["TextMarkBlockRefID"] for c in paragraph["Children"]
                  if c.get("TextMarkType") == "block-ref")
    for path in (GUIDE_DOC, GUIDE_META, Path(GUIDE) / CONF, Path(GUIDE) / f"{target}.sy"):
        (source / path).parent.mkdir(exist_ok=True, parents=True)
        shutil.copyfile(guide / path, source / path)
    original = files(source)
    old = configs(source)[GUIDE]["name"]
    assert doc["Properties"]["title"] == old

    # Produce an independent baseline using the kernel's own rename route.
    folder = root / "guide-native"
    data = folder / "workspace/data"
    shutil.copytree(source, data)
    with kernel_api(folder, args.app, args.kernel) as base:
        api(base, "setting/setFiletree", boxDocEnabled=True)
        before = box_doc_state(base, paragraph["ID"], old, True)
        api(base, "notebook/renameNotebook", notebook=GUIDE, name=GUIDE_NAME)
        api(base, "sqlite/flushTransaction")
        baseline = box_doc_state(base, paragraph["ID"], GUIDE_NAME, True)
        assert before["body"] == baseline["body"] and target in baseline["body"]
        native = json.loads((data / GUIDE_DOC).read_bytes())
    output = root / "guide-rust"
    result = run_rust(source, output, "--box-doc")
    assert files(output / "snapshot") == files(source) == original
    assert result["root"] == GUIDE and result["after"]["tree"][GUIDE_NAME][GUIDE]["title"] == GUIDE_NAME
    current = output / "current"
    assert (current / GUIDE_META).read_bytes() == original[GUIDE_META]
    assert configs(current)[GUIDE] == dict(configs(source)[GUIDE], name=GUIDE_NAME)
    saved = json.loads((current / GUIDE_DOC).read_bytes())
    assert saved["Children"] == doc["Children"]
    assert saved["Properties"]["custom-sy-notebook-title-source"] == "document"
    # The two independent edits can have different wall-clock timestamps.
    for item in (saved, native):
        assert item["Properties"].pop("updated").isdigit()
    assert saved == native, (saved, native)

    folder = root / "guide-reopen"
    shutil.copytree(current, folder / "workspace/data")
    with kernel_api(folder, args.app, args.kernel) as base:
        # Check before enabling the feature so kernel reconciliation cannot
        # conceal an incomplete rename in the exported document.
        disabled = box_doc_state(base, paragraph["ID"], GUIDE_NAME, False)
        api(base, "setting/setFiletree", boxDocEnabled=True)
        opened = box_doc_state(base, paragraph["ID"], GUIDE_NAME, True)
        assert opened == baseline and disabled["body"] == before["body"]
    print("SiYuan verified the linked notebook document with the feature off and on", flush=True)
    return {"before": before, "native_rename": baseline, "rust": result,
            "reopened_disabled": disabled, "reopened_enabled": opened,
            "snapshot_files": len(original)}


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--report", type=Path, help="write notebook and document comparisons to a new JSON file")
    parser.add_argument("--app", type=Path, default=ROOT.parent / "siyuanVIP/app")
    parser.add_argument("--kernel", type=Path, default=ROOT.parent / ".siyuan-dev/SiYuan-Kernel")
    args = parser.parse_args()
    args.app = args.app.resolve()
    args.kernel = args.kernel.resolve()
    with tempfile.TemporaryDirectory() as tmp:
        root = Path(tmp)
        source, output, returned = root / "source", root / "rust", root / "returned"
        before, original, empty, ids = native_fixture(root / "native", args, source)
        untouched = files(source)
        receipt = run_rust(source, output)
        assert receipt["before"] == before, (receipt["before"], before)
        assert files(output / "snapshot") == files(source) == untouched
        current = output / "current"
        destination = compare_configs(source, current, original, empty)
        assert not (current / original / f"{ids[0]}.sy").exists()
        print("Rust imported the original notebooks and retained the exact snapshot", flush=True)
        opened, back = reopen(root / "edited", args, current, receipt, original, destination, ids, returned)
        local = standalone(root / "standalone", args, output / "standalone")
        print("SiYuan verified new, renamed, empty and standalone notebooks and the moved subtree", flush=True)
        second = files(returned)
        reread = run_rust(returned, root / "reimport", "--read-back")
        assert reread == back, (reread, back)
        assert files(root / "reimport/snapshot") == files(returned) == second
        assert files(source) == untouched
        box_doc = box_doc_sample(root, args)
        if args.report:
            report = {"box_doc": box_doc, "siyuan_initial": before, "rust": receipt, "siyuan_reopened": opened,
                      "config_before": configs(source), "config_after": configs(current),
                      "standalone": local, "siyuan_return": back, "rust_reimport": reread,
                      "initial_snapshot_files": len(untouched), "return_snapshot_files": len(second)}
            with args.report.open("x", encoding="utf-8") as out:
                json.dump(report, out, ensure_ascii=False, indent=2)
                out.write("\n")
        print("Rust re-imported the notebooks created and renamed by SiYuan")


if __name__ == "__main__":
    main()
