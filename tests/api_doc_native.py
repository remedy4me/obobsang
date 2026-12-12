"""Native read-only document planning and navigation through Go, CLI and HTTP."""
import json
import os
from pathlib import Path
import re
import subprocess
import tempfile

from api_native import (BOX, DOC, H1, H2, H3, H1B, CHILD, CHILD_PATH, HIDDEN, CP,
                        P1, P2, LIST, ITEM, PATH, MISSING, ROOT, PARAGRAPH_DOM,
                        differences, kernel_api, post, query, rust_api)
from api_av_native import AV, prepare, write
from dom_tokens import DOM

ANN = "20261019000000-annot01"
PLAN = "filetree/planDocCreate"
TARGET = "filetree/getDocCreateTarget"
REF = "block/checkBlockRef"
DOC_LEVEL = "block/getDocHeadingLevelTransaction"
LEVEL = "block/getHeadingLevelTransaction"
DOM_PATH = "block/getHeadingChildrenDOM"
SOURCE = "ref/getBacklinkDatabases"


def seed_docs(data, structured):
    prepare(data, True)
    file = data / BOX / (HIDDEN + ".sy")
    root = json.loads(file.read_bytes())
    prev = json.loads(json.dumps(root["Children"][1]).replace("20261027", "20261026"))
    root["Children"].insert(0, prev)
    for i, node in enumerate((prev, root["Children"][2])):
        node["ListData"] = dict(Typ=1, Start=4-i, Delimiter=46)
        node["Children"][0]["ListData"] = dict(Typ=1, Num=4-i, Delimiter=46)
    children = prev["Children"][0]["Children"][0]["Children"]
    for suffix in ("?x", "#tag"):
        children.append(dict(Type="NodeTextMark", TextMarkType="file-annotation-ref",
                             TextMarkFileAnnotationRefID="assets/test.pdf/" + ANN + suffix,
                             TextMarkTextContent="标注"))
    write(file, root)
    for path, bind in ((PATH, False), (CHILD_PATH, True)):
        file = data / BOX / path[1:]
        doc = json.loads(file.read_bytes())
        props = doc["Children"][0]["Properties"]
        if bind:
            props["custom-avs"] = AV
        else:
            props.pop("custom-avs")
        write(file, doc)
    file = data / "storage/av" / (AV + ".json")
    av = json.loads(file.read_bytes())
    av["keyValues"][0]["values"][1]["block"]["id"] = CP
    write(file, av)
    if structured:
        file = data / BOX / ".siyuan/conf.json"
        cfg = json.loads(file.read_bytes())
        del cfg["docCreateTemplatePath"]
        cfg["docCreateTarget"] = dict(version=2, notebook=BOX, anchor=dict(kind="notebookRoot"),
                                      up=0, parents=["父文档", "新的/父级"], title="安排", onMissingParent="create")
        cfg["refCreateSavePath"] = "/父文档/计划.sy"
        write(file, cfg)


def navigation():
    for kind, options in (("Delete", {}), ("Insert", {}), ("Fold", dict(scope="children")),
                          ("Fold", dict(scope="siblings")), ("Level", dict(level=2))):
        for key in (H1, H2, P2, DOC, MISSING):
            yield "block/getHeading" + kind + "Transaction", dict(id=key, **options)
    for key in (H1, H2, H3):
        for flag in (True, False):
            yield DOM_PATH, dict(id=key, removeFoldAttr=flag)
    for key in (P1, H1, MISSING, "bad"):
        yield DOM_PATH, dict(id=key)
    for key in (DOC, CHILD, MISSING, "bad", "", P1):
        yield DOC_LEVEL, dict(id=key)
    for a, b in ((0, 0), (1, 2), (1, 6), (2, 3), (2, 2), (5, 1), (1, 0), (1, 7)):
        for sub in (True, False):
            yield DOC_LEVEL, dict(id=DOC, notebook=BOX, source=a, target=b, withSubheadings=sub)
    for body in ({}, dict(level=3), dict(ids=[], level=2), dict(id=H1, level=7), dict(id=H2, level=4),
                 dict(ids=[H1, H2], level=3), dict(ids=[H1, MISSING], level=2), dict(id=H1, level="3"),
                 dict(ids=[H1, P2], level=2), dict(ids=[H1B, H1, H1B], level=5), dict(ids=[2], level=1)):
        yield LEVEL, body
    yield "block/getHeadingFoldTransaction", dict(id=H1, scope="invalid")
    for body in ({}, dict(ids=[]), dict(ids=[""]), dict(ids=["bad"]), dict(ids=[MISSING]),
                 dict(ids=[P2]), dict(ids=[H1]), dict(ids=[DOC]), dict(ids=[DOC, CHILD]), dict(ids=[P2, CP]),
                 dict(ids=[P1], deletedIDs=[CP]), dict(ids=[CP], deletedIDs=[CP]),
                 dict(scope="documents", paths=[PATH]), dict(scope="documents", paths=["bad"]),
                 dict(scope="documents", paths=["/" + MISSING + ".sy"]), dict(scope="notebook", notebook=BOX),
                 dict(scope="notebook", notebook=MISSING), dict(scope="invalid")):
        yield REF, body
    for key in (LIST, ITEM, "", P2, MISSING, "bad"):
        yield "block/getOrderedListContinueStart", dict(id=key)
    for key in (ANN, "assets/test.pdf/" + ANN, ANN + "?x", MISSING, ""):
        yield "block/getRefIDsByFileAnnotationID", dict(id=key)
    for value in ("plain", PARAGRAPH_DOM, " A &amp; B ", "甲\n乙", ""):
        yield "block/getDOMText", dict(dom=value)
    for key in (P2, DOC, H1, MISSING, "bad"):
        for q in ({}, dict(containChildren=False), dict(keyword="子文档"), dict(keyword="不存在"),
                  dict(sourceFilter=dict(excludedNotebookIDs=[BOX]))):
            yield SOURCE, dict(id=key, **q)


def targets(structured):
    for op in ("getDocCreateSavePath", "getRefCreateSavePath", "getShorthandSavePath"):
        yield "filetree/" + op, dict(notebook=BOX)
    for purpose in ("document", "reference", "dailyNote", "bad"):
        yield TARGET, dict(notebook=BOX, purpose=purpose)
    for purpose in ("document", "reference", "dailyNote"):
        yield PLAN, dict(notebook=BOX, purpose=purpose, title="新文档", id=MISSING,
                         contextID=DOC, time="2026-01-02T07:00:00Z")
    if structured:
        for purpose in ("document", "reference"):
            for b in ({}, dict(title="测试"), dict(title="子文档", reuse=True),
                      dict(placement="child", contextID=DOC), dict(title=" a b ")):
                yield PLAN, dict(id=MISSING, notebook=BOX, purpose=purpose, **b)
    else:
        for b in ({}, dict(title=""), dict(title="  测试  "), dict(title="测试", placement="child"),
                  dict(contextID=P2, title="测试"), dict(contextID=CHILD, title="测试"),
                  dict(contextID=MISSING), dict(id="bad"), dict(id=DOC, title="测试"),
                  dict(title="测试", targetRevision="old"), dict(title="父文档", reuse=True),
                  dict(title="文档", date="2026-10-01")):
            yield PLAN, dict(dict(notebook=BOX, id=MISSING, purpose="reference"), **b)
        for key in (MISSING, "bad"):
            yield TARGET, dict(notebook=key, purpose="reference")


LEGACY = list(navigation()) + list(targets(False))
LEGACY += [(op, {}) for op in sorted({op for op, _ in LEGACY}) if (op, {}) not in LEGACY]
STRUCTURED = list(targets(True))
CASES = LEGACY + STRUCTURED


def canonical(api, response):
    """Mask only generated IDs, and compare HTML attributes without map order."""
    data = response["data"]
    if not data or response["code"] != 0:
        return
    if api == DOM_PATH:
        response["data"] = DOM(data).parts
    if api.endswith("Transaction"):
        tx = data.get("transaction", data)
        if not tx:
            return
        fresh = {}
        for group in ("doOperations", "undoOperations"):
            for action in tx[group] or []:
                if api == "block/getHeadingInsertTransaction":
                    key = action["id"]
                    assert re.fullmatch(r"[0-9]{14}-[0-9a-z]{7}", key)
                    if group == "doOperations":
                        assert key not in fresh and f'data-node-id="{key}"' in action["data"]
                        fresh[key] = f"new-{len(fresh)}"
                        action["data"] = action["data"].replace(key, fresh[key])
                    action["id"] = fresh[key]
                if action["data"]:
                    action["data"] = DOM(action["data"]).parts
    if api == PLAN:
        ids = {}
        for step in data["steps"][:-1]:
            key = step["id"]
            assert key not in ids and re.fullmatch(r"[0-9]{14}-[0-9a-z]{7}", key)
            ids[key] = f"parent-{len(ids)}"
        for step in data["steps"]:
            for item in [step] + step.get("nameConditions", []):
                for key in ("id", "parentID", "expectedID"):
                    if item.get(key) in ids:
                        item[key] = ids[item[key]]


def run(folder, structured, cases):
    data, db = folder / "workspace/data", folder / "db"
    seed_docs(data, structured)
    bins = Path(os.environ.get("CARGO_TARGET_DIR", ROOT / "target")) / "debug"
    cli = bins / "obobsang-cli"
    subprocess.run([bins / "examples/api_fixture", data, db], check=True)
    errors = []
    successes = set()
    with kernel_api(folder, ROOT.parent / "siyuanVIP/app", ROOT.parent / ".siyuan-dev/SiYuan-Kernel") as base, \
            rust_api(cli, db) as http:
        for path, body in cases:
            native = post(base, path, body)
            if native["code"] == 0:
                successes.add(path)
            if path == SOURCE and body == dict(id=P2):
                assert [row["id"] for row in native["data"]] == [AV]
            canonical(path, native)
            for label, response in (("CLI", query(cli, db, path, body)), ("HTTP", http(path, body))):
                canonical(path, response)
                if native != response:
                    errors.append((path, label, body, list(differences(native, response))[:3]))
    if errors:
        for error in errors[:12]:
            print(str(error)[:320])
        raise AssertionError(f"{len(errors)} mismatched responses")
    return successes


if __name__ == "__main__":
    routes = set()
    for mode, samples in ((False, LEGACY), (True, STRUCTURED)):
        with tempfile.TemporaryDirectory(prefix="native-doc-") as tmp:
            routes.update(run(Path(tmp), mode, samples))
    assert routes == {path for path, _ in CASES}
    print(f"{len(CASES)} requests across {len(routes)} routes matched Go, CLI and HTTP")
