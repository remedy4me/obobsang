"""Compare linked notebook titles, native history rollback and document creation in temporary workspaces."""

import argparse
from contextlib import contextmanager
from copy import deepcopy
import json
from pathlib import Path
import shutil
import subprocess
import sys
import tempfile
import html

sys.dont_write_bytecode = True
from notebook_compat import CONF, GUIDE, GUIDE_DOC, GUIDE_META, ROOT, api, configs, files, kernel_api, ready

BOX_CONF = Path(GUIDE) / CONF
PLAIN = '  示例 " & <符号> / 缩进  '
RICH = "原版 & <新> / 指南"
REVISED = '笔记 "修订" & 📚 / 指南'
MANUAL = "手册 / 手工 📖"
ZH_EMPTY = "未命名文档"
SOURCE = "custom-sy-notebook-title-source"


def read(path):
    return json.loads(path.read_bytes())


def inputs(root, args):
    guide = args.app / "guide"
    first = read(guide / GUIDE_DOC)["Children"][0]
    target = next(c["TextMarkBlockRefID"] for c in first["Children"]
                  if c.get("TextMarkType") == "block-ref")
    for path in (GUIDE_DOC, GUIDE_META, BOX_CONF, Path(GUIDE) / f"{target}.sy"):
        file = root / "original" / path
        file.parent.mkdir(parents=True, exist_ok=True)
        shutil.copyfile(guide / path, file)
    conf = read(guide / BOX_CONF)
    conf["compatExtension"] = {"preserve": [1, "附加配置"]}
    for name in ("original", "manual"):
        path = root / name / BOX_CONF
        path.parent.mkdir(parents=True, exist_ok=True)
        if name == "manual":
            conf["name"] = MANUAL
        path.write_text(json.dumps(conf, ensure_ascii=False, indent=2), encoding="utf-8")
    return target


@contextmanager
def opened(args, source):
    # Give each export a clean kernel, including clean indexes and file-tree preferences.
    with tempfile.TemporaryDirectory() as tmp:
        folder = Path(tmp)
        data = folder / "workspace/data"
        shutil.copytree(source, data)
        with kernel_api(folder, args.app, args.kernel) as base:
            ready(base, GUIDE)
            yield base, data


def enable(base):
    api(base, "setting/setFiletree", boxDocEnabled=True)
    api(base, "sqlite/flushTransaction")


def set_title(base, nodes):
    current = api(base, "block/getDocTitle", id=GUIDE)
    source = dict(spec=1, format="inline-ast", content=json.dumps(nodes, ensure_ascii=False))
    op = dict(action="setDocTitle", id=GUIDE, data=dict(source=source, expectedRevision=current["revision"]))
    api(base, "transactions", app="obobsang", session="titles", reqId=1, transactions=[dict(doOperations=[op])])
    api(base, "sqlite/flushTransaction")


def rollback(base, data, doc):
    path = Path("history/2026-01-01-010101-update") / GUIDE_DOC
    saved = data.parent / path
    saved.parent.mkdir(exist_ok=True, parents=True)
    shutil.copyfile(doc, saved)
    api(base, "history/rollbackDocHistory", historyPath=str(path))
    api(base, "sqlite/flushTransaction")


def inspect(base, data, text, name, target, enabled, *, rollback=False):
    listing = api(base, "notebook/lsNotebooks")
    assert listing["boxDocEnabled"] is enabled
    book, = listing["notebooks"]
    assert book["id"] == GUIDE and book["name"] == name, (book, name)
    assert configs(data)[GUIDE]["name"] == ready(base, GUIDE)["name"] == name
    assert read(data / GUIDE_META) == {"spec": 1, "boxDocID": GUIDE}
    title = api(base, "block/getDocTitle", id=GUIDE)
    info = api(base, "block/getBlockInfo", id=GUIDE)
    # getBlockAttrs may retain the preceding title in the live Go IAL cache
    # after rollback. Check disk, getDocTitle and getBlockInfo independently,
    # and require getBlockAttrs on every clean reopen, including both restores.
    attrs = read(data / GUIDE_DOC)["Properties"]
    assert html.unescape(attrs["title"]) == text
    if not rollback:
        assert api(base, "attr/getBlockAttrs", id=GUIDE)["title"] == text
    assert info["box"] == info["rootID"] == title["id"] == title["notebook"] == GUIDE
    assert info["path"] == f"/{GUIDE}.sy" and attrs["custom-hidden"] == "true"
    assert attrs["icon"] == book["icon"] == info["rootIcon"] == "1f4d4"
    assert info["rootTitle"] == title["text"] == text, (info, attrs, text)
    assert info["rootTitleEmpty"] == title["empty"] == (not text)
    assert title["format"] == ("inline-ast" if text in (RICH, REVISED) else "plain")
    if target:
        assert attrs[SOURCE] == "document"
        para = read(data / GUIDE_DOC)["Children"][0]["ID"]
        body = api(base, "block/getBlockKramdown", id=para)["kramdown"]
        assert target in body and api(base, "block/getBlockInfo", id=target)["rootID"] == target
    else:
        body = None
    # The title AST is itself encoded as a JSON string. Compare parsed nodes.
    if title["source"] is not None:
        title["source"]["content"] = json.loads(title["source"]["content"])
    return {"book": book["name"], "title": title["text"], "format": title["format"],
            "empty": title["empty"], "source": title["source"], "blockDOM": title["blockDOM"],
            "body": body, "icon": book["icon"], "path": info["path"]}


def native_controls(args, source, target):
    results, documents = {}, {}
    original, rich = source / "original", source / "native_rich"
    with opened(args, original) as (base, data):
        enable(base)

        def capture(key, text):
            name = text or configs(data)[GUIDE]["name"]
            assert text or name in ("Untitled", ZH_EMPTY)
            results[key] = inspect(base, data, text, name, target, True, rollback=key.startswith("restore_"))
            documents[key] = read(data / GUIDE_DOC)

        set_title(base, [dict(Type="NodeText", Data=PLAIN)])
        capture("plain", PLAIN)
        nodes = [dict(Type="NodeTextMark", TextMarkType="strong", TextMarkTextContent="原版 &amp; &lt;新&gt;"),
                 dict(Type="NodeText", Data=" / "),
                 dict(Type="NodeTextMark", TextMarkType="em", TextMarkTextContent="指南")]
        set_title(base, nodes)
        capture("rich", RICH)
        for path in files(original):
            (rich / path).parent.mkdir(parents=True, exist_ok=True)
            shutil.copyfile(data / path, rich / path)
        nodes[0].update(TextMarkType="mark", TextMarkTextContent="笔记 &quot;修订&quot; &amp; 📚")
        set_title(base, nodes)
        capture("edit_rich", REVISED)
        rollback(base, data, rich / GUIDE_DOC)
        capture("restore_rich", RICH)
        rollback(base, data, original / GUIDE_DOC)
        capture("restore_plain", configs(original)[GUIDE]["name"])
        set_title(base, [dict(Type="NodeText", Data="甲" * 600)])
        capture("long", "甲" * 600)
        set_title(base, [])
        capture("empty", "")

    with opened(args, source / "manual") as (base, data):
        assert not (data / GUIDE_DOC).exists()
        enable(base)
        results["manual"] = inspect(base, data, MANUAL, MANUAL, None, True)
        documents["manual"] = read(data / GUIDE_DOC)
    return results, documents


def compare_document(key, expected, actual):
    # Restored timestamps and the rich source are part of the restored version.
    if key.startswith("restore_"):
        assert actual == expected, key
        return
    left, right = deepcopy(expected), deepcopy(actual)
    for doc in (left, right):
        if key == "manual":
            # Each creator allocates its own empty paragraph ID and creation time.
            child, = doc.pop("Children")
            uid = child["ID"]
            assert uid != GUIDE and uid[:14].isdigit()
            assert child == {"ID": uid, "Type": "NodeParagraph", "Properties": {"id": uid, "updated": uid[:14]}}
        else:
            when = doc["Properties"].pop("updated")
            assert len(when) == 14 and when.isdigit()
        if "DocumentTitle" in doc:
            # Compare all AST fields, independent of JSON key order and Unicode escapes.
            title = doc["DocumentTitle"]
            title["content"] = json.loads(title["content"])
    assert left == right, (key, left, right)


def verify_export(args, source, key, path, receipt, control, native, target):
    name = control["title"] or ZH_EMPTY
    assert receipt["name"] == name and receipt["title"] == control["title"]
    assert receipt["format"] == control["format"] and receipt["links"] == (0 if key == "manual" else 1)
    assert configs(path)[GUIDE] == dict(configs(source)[GUIDE], name=name)
    assert read(path / GUIDE_META) == {"spec": 1, "boxDocID": GUIDE}
    if key != "manual":
        assert (path / GUIDE_META).read_bytes() == (source / GUIDE_META).read_bytes()
        linked = Path(GUIDE) / f"{target}.sy"
        assert read(path / linked) == read(source / linked), (key, target)
    document = read(path / GUIDE_DOC)
    compare_document(key, native, document)
    # Before enabling the feature, SiYuan must already read the saved name.
    # On enable, the name of an empty title follows the kernel's UI language.
    with opened(args, path) as (base, data):
        before = inspect(base, data, control["title"], name, target, False)
        assert before == dict(control, book=name), (key, before, control)
        enable(base)
        after = inspect(base, data, control["title"], control["book"], target, True)
        assert after == control, (key, after, control)
    print(f"SiYuan verified {key} before and after enabling notebook documents", flush=True)
    return {"name_before_enable": before["book"], "after_enable": after,
            "properties": document["Properties"], "spec": document["Spec"],
            "metadata": read(path / GUIDE_META)}


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--app", type=Path, default=ROOT.parent / "siyuanVIP/app")
    parser.add_argument("--kernel", type=Path, default=ROOT.parent / ".siyuan-dev/SiYuan-Kernel")
    parser.add_argument("--report", type=Path, help="write results to a new JSON file")
    args = parser.parse_args()
    args.app, args.kernel = args.app.resolve(), args.kernel.resolve()
    with tempfile.TemporaryDirectory() as tmp:
        root = Path(tmp)
        source, output = root / "source", root / "output"
        target = inputs(source, args)
        controls, native = native_controls(args, source, target)
        originals = {p.name: files(p) for p in source.iterdir()}
        output.mkdir()
        rust = json.loads(subprocess.check_output([
            "cargo", "run", "--locked", "--offline", "--no-default-features",
            "--example", "notebook_title_interop", "--", source, output], cwd=ROOT))
        assert controls.keys() == rust.keys()
        for kind, saved in originals.items():
            assert files(source / kind) == files(output / f"snapshot_{kind}") == saved
        reopened = {}
        for key, control in controls.items():
            kind = {"manual": "manual", "edit_rich": "native_rich", "restore_rich": "native_rich"}.get(key, "original")
            reopened[key] = verify_export(args, source / kind, key, output / key, rust[key], control,
                                          native[key], None if key == "manual" else target)
        if args.report:
            with args.report.open("x", encoding="utf-8") as out:
                json.dump({"siyuan_controls": controls, "rust": rust, "siyuan_reopened": reopened,
                           "snapshot_files": {k: len(v) for k, v in originals.items()},
                           "reference_target": target}, out, ensure_ascii=False, indent=2)
                out.write("\n")
        print("All notebook titles, references, configurations and original snapshots verified")


if __name__ == "__main__":
    main()
