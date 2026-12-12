"""Generate a deterministic, disposable SiYuan data directory for desktop benchmarks.

    python3 tests/large_library.py /new/path/data --documents 10000

Never pass a production workspace. The destination must not exist.
"""
import argparse
import hashlib
import json
from pathlib import Path

BOX = "20261020120000-bench01"
DATE = "20261020123000"


def identifier(kind, n):
    return f"{DATE}-{kind}{n:06d}"


def title(n):
    return f"项目笔记 {n:06d}"


def make_document(index, count):
    doc_id = identifier("d", index)
    target = (index + 1) % count
    root = {"ID": doc_id, "Type": "NodeDocument", "Spec": "2",
            "Properties": {"id": doc_id, "title": title(index), "updated": DATE, "type": "doc"},
            "Children": []}
    for i, prefix in enumerate("hapqr"):
        block_id = identifier(prefix, index)
        row = {"ID": block_id, "Type": "NodeParagraph",
               "Properties": {"id": block_id, "updated": DATE}, "Children": []}
        text = f"工作记录 {index} 第 {i} 段。记录计划、想法和下一步。Daily notes and summaries."
        if i == 0:
            row.update(Type="NodeHeading", HeadingLevel=2)
            text = "项目回顾"
        elif i == 3:
            text = f"计划回顾{title((index + 2) % count)}，并检查记录的完整性。"
        elif i == 4:
            text = "相关文档 "
        row["Children"].append({"Type": "NodeText", "Data": text})
        if i == 4:
            row["Children"].append({"Type": "NodeTextMark", "TextMarkType": "block-ref",
                                    "TextMarkBlockRefID": identifier("d", target),
                                    "TextMarkBlockRefSubtype": "s", "TextMarkTextContent": title(target)})
        root["Children"].append(row)
    return root


def generate(data, count):
    if not 3 <= count <= 100_000:
        raise ValueError("expected 3 to 100000 documents")
    data.mkdir(parents=True, exist_ok=False)
    meta = data / BOX / ".siyuan"
    meta.mkdir(parents=True)
    digest = hashlib.sha256()
    total = 0

    def put(name, obj):
        nonlocal total
        payload = json.dumps(obj, ensure_ascii=False, separators=(",", ":"), sort_keys=True).encode()
        with (data / BOX / name).open("xb") as target:
            target.write(payload)
        digest.update(name.encode() + b"\0" + payload + b"\0")
        total += len(payload)

    put(".siyuan/conf.json", {"name": "性能测试", "closed": False, "sort": 0})
    for i in range(count):
        doc = make_document(i, count)
        put(doc["ID"] + ".sy", doc)
    focus = count // 2
    return {"documents": count, "blocks": count * 6, "references": count,
            "focus": identifier("d", focus), "title": title(focus),
            "bytes": total, "sha256": digest.hexdigest()}


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("data", type=Path)
    parser.add_argument("--documents", type=int, default=10_000)
    options = parser.parse_args()
    print(json.dumps(generate(options.data, options.documents), ensure_ascii=False, indent=2))
