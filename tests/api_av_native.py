"""Go versus CLI versus token-protected HTTP. Synthetic AVs in a fresh workspace."""
import json
import os
from pathlib import Path
import re
import subprocess
import tempfile

from api_native import (BOX, DOC, MISSING, P1, P2, ROOT, SIBLING, differences,
                        kernel_api, post, query, rust_api, seed)

AV, TB = "20240208155918-uylgwbj", "20261027000000-avtab01"
K, X, V = "20240208155918-gex3vhc", "20240208160021-bpcl3hm", "20240208155918-7wjzu7p"
FIRST, SECOND = "20240208155931-cr0e00b", "20240208160855-iv1fsnu"
B, BT = "20240208155918-uylgwba", "20240208155918-tylgwba"
BK, BX, BV = "20240208155918-kylgwba", "20240208155918-xylgwba", "20240208155918-vylgwba"
BR = "20240208155918-rylgwba"
A, I = dict(avID=AV), dict(id=AV)


def write(path, value):
    path.write_text(json.dumps(value, ensure_ascii=False), encoding="utf-8")


def prepare(data, filtered):
    seed(data)
    storage = data / "storage/av"
    storage.mkdir(parents=True)
    for note, block, av, view in [(DOC, TB, AV, V), (SIBLING, BT, B, BV)]:
        path = data / BOX / (note + ".sy")
        doc = json.loads(path.read_bytes())
        doc["Children"].append(dict(ID=block, Type="NodeAttributeView", AttributeViewID=av,
                                    AttributeViewType="table", Properties={
                                        "id": block, "updated": block[:14], "custom-sy-av-view": view}))
        if note == DOC:
            doc["Children"][0]["Properties"]["custom-avs"] = AV
        write(path, doc)

    def cell(suffix, key, item, kind, **kwargs):
        return dict(id="20240208155932-xyjs1n" + suffix, keyID=key, blockID=item, type=kind, **kwargs)

    primary = dict(key=dict(id=K, type="block", name="题名"), values=[
        cell("a", K, FIRST, "block", isDetached=True, block=dict(id=FIRST, content="三体")),
        cell("b", K, SECOND, "block", block=dict(id=P1, content="起始 First paragraph", refSubtype="d")),
    ])
    author = dict(key=dict(id=X, type="text", name="作者"), values=[
        cell("c", X, FIRST, "text", text=dict(content="刘慈欣")),
    ])
    view = dict(id=V, name="本月", type="table", itemIds=[FIRST, SECOND],
                table=dict(id="20240208155918-j5lys77", columns=[dict(id=K), dict(id=X, hidden=True)]))
    if filtered:
        author["values"].append(cell("d", X, SECOND, "text", text=dict(content="作者B")))
        view["filters"] = [dict(column=X, operator="Contains", value=dict(type="text", text=dict(content="刘")))]
    write(storage / (AV + ".json"), dict(spec=17, id=AV, name="书单", keyValues=[primary, author],
                                         keyIDs=[K, X], viewID=V, views=[view]))
    journal = dict(key=dict(id=BK, type="block", name="题名"), values=[
        cell("e", BK, BR, "block", isDetached=True, block=dict(id=BR, content="读后感"))])
    link = dict(key=dict(id=BX, type="relation", name="关联", relation=dict(avID=AV)), values=[
        cell("f", BX, BR, "relation", relation=dict(blockIDs=[FIRST, SECOND]))])
    records = dict(id=BV, name="记录", type="table", itemIds=[BR],
                   table=dict(id="20240208155918-j5lys71", columns=[dict(id=BK), dict(id=BX)]))
    write(storage / (B + ".json"), dict(spec=17, id=B, name="日志", keyValues=[journal, link],
                                        keyIDs=[BK, BX], viewID=BV, views=[records]))
    # Native reverse index, MessagePack {AV: [B]} with two fixed 22-byte IDs.
    (storage / "relations.msgpack").write_bytes(b"\x81\xb6" + AV.encode() + b"\x91\xb6" + B.encode())


def cases():
    ids = [P1, FIRST, SECOND, MISSING]
    regular = [
        ("getAttributeView", I), ("getAttributeView", dict(id=B)),
        ("getAttributeView", dict(I, blockID=TB)), ("getAttributeView", dict(id=MISSING)),
        ("getAttributeViewKeysByID", A), ("getAttributeViewKeysByAvID", A),
        ("getAttributeViewKeysByAvID", dict(avID=MISSING)),
        ("getAttributeViewItemIDsByBoundIDs", dict(A, blockIDs=ids)),
        ("getAttributeViewBoundBlockIDsByItemIDs", dict(A, itemIDs=ids)),
        ("getAttributeViewItemIDsByBoundIDs", dict(A, blockIDs=[])),
        ("getAttributeViewBoundBlockIDsByItemIDs", dict(A, itemIDs=[])),
        ("getAttributeViewItemStatuses", dict(I, itemIDs=ids)),
        ("getAttributeViewItemStatuses", dict(I, itemIDs=[])),
        ("getMirrorDatabaseBlocks", A), ("getMirrorDatabaseBlocks", dict(avID=MISSING)),
        ("getAttributeViewFilterSort", dict(I, blockID=TB)),
        ("getAttributeViewFilterSort", dict(id=MISSING, blockID=TB)),
        ("searchAttributeView", dict(keyword="书")), ("searchAttributeView", dict(keyword="书", blockID=TB)),
        ("searchAttributeView", dict(keyword="书", excludes=[AV])),
        ("searchAttributeViewRollupDestKeys", dict(A, keyword="")),
        ("searchAttributeViewRelationKey", dict(A, keyword="")),
        ("searchAttributeViewRelationKey", dict(avID=B, keyword="关")),
    ]
    for key in (K, X, MISSING, "bad"):
        regular.append(("getAttributeViewFieldViews", dict(A, keyID=key)))
    for keys in ([], [X], [X, K, X], [MISSING], None, [None], [1], "bad"):
        regular.append(("getAttributeViewKeysByID", dict(A, keyIDs=keys)))
    for kw in ({}, dict(keyword="FIRST"), dict(keyword="无匹配"), dict(page=1, pageSize=1),
               dict(page=2, pageSize=1), dict(page=8), dict(page=0, pageSize=0),
               dict(blockIDs=[FIRST, P1, FIRST, MISSING]), dict(blockIDs=[SECOND], keyword="xyz"),
               dict(blockIDs="bad"), dict(blockIDs=[None, 17, ""]), dict(page="bad"), dict(keyword=42)):
        regular.append(("getAttributeViewPrimaryKeyValues", dict(I, **kw)))
    for q in (["三体"], ["作者B"], ["FIRST"], ["First"], ["刘"], [""], ["无"], ["起始", "三体"], []):
        regular.append(("getAttributeViewSearchTarget", dict(id=TB, keywords=q)))
    for q in ("作者", "刘", "FIRST", " 起 始 ", "起始 作者B", "无"):
        regular.append(("getAttributeViewItemStatuses", dict(I, itemIDs=ids, query=q)))
    for q in ("书", "本月", "日志", "记录", "无", "书 单"):
        regular.append(("searchAttributeView", dict(keyword=q, includeViewMatches=True)))
    for op in ("getAttributeViewKeys", "getAttributeViewBacklinks"):
        for b in (dict(id=P1), dict(id=P2), dict(A, itemID=FIRST), dict(A, itemID=SECOND),
                  dict(A, valueID="20240208155932-xyjs1nb"), dict(id=MISSING), dict(A, itemID=MISSING)):
            regular.append((op, b))
    return regular + [(op, {}) for op in sorted({op for op, _ in regular})]


# Same format as api_native.CASES. Both modes replay the full matrix.
MODES = (True, False)
MATRIX = [("av/" + op, body) for op, body in cases()]
CASES = MATRIX * len(MODES)


def canonical(response, op, filtered):
    if not filtered and op == "getAttributeViewKeys":
        for row in response.get("data") or []:
            for field in row["keyValues"]:
                cell = field["values"][0]
                if cell["blockID"] == SECOND and cell["keyID"] == X:
                    # SiYuan randomizes this suffix on every read of an absent cell.
                    assert re.fullmatch(SECOND[:14] + "-[a-z0-9]{7}", cell["id"])
                    cell["id"] = SECOND[:14] + "-<new>"
    return response


def run(folder, filtered):
    data, db = folder / "workspace/data", folder / "db"
    prepare(data, filtered)
    bins = Path(os.environ.get("CARGO_TARGET_DIR", ROOT / "target")) / "debug"
    cli = bins / "obobsang-cli"
    subprocess.run([bins / "examples/api_fixture", data, db], check=True)
    with kernel_api(folder, ROOT.parent / "siyuanVIP/app", ROOT.parent / ".siyuan-dev/SiYuan-Kernel") as base, \
            rust_api(cli, db) as http:
        successes = set()
        for path, body in MATRIX:
            op = path.removeprefix("av/")
            native = canonical(post(base, path, body), op, filtered)
            if native["code"] == 0:
                successes.add(op)
            if op == "getAttributeViewBacklinks" and body == dict(id=P1):
                assert native["data"]["total"] == 1
            for label, response in (("CLI", query(cli, db, path, body)), ("HTTP", http(path, body))):
                actual = canonical(response, op, filtered)
                if native != actual:
                    raise AssertionError((label, filtered, op, body, list(differences(native, actual))[:5]))
        assert len(successes) == 16


if __name__ == "__main__":
    for mode in MODES:
        with tempfile.TemporaryDirectory(prefix="native-av-") as tmp:
            run(Path(tmp), mode)
    print(f"{len(CASES)} requests across 16 routes matched Go, CLI and HTTP")
