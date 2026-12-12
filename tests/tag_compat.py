"""Compare tag hierarchy, edits and timestamps with an isolated SiYuan kernel.

Run python3 tests/tag_compat.py. The kernel creates one new tag before Rust
imports the workspace. Both writers independently rename the same subtree and
remove its exact label, then each reader opens the other writer's results.
"""

import argparse
from collections import Counter
from html import escape, unescape
from itertools import groupby
import json
from pathlib import Path
import shutil
import subprocess
import sys
import tempfile

sys.dont_write_bytecode = True
from api_native import BOX, CHILD, CP, DOC, P1, P2, ROOT, differences, kernel_api, post

DATES = "custom-sy-tag-created"
OLD, NEW = "Plan", "Active/Plan"
CREATED = "新建/任务"
CASES = [
    {}, {"sort": 1}, {"sort": 4}, {"sort": 5}, {"sort": 6}, {"sort": 7}, {"sort": 8},
    {"sort": 16}, {"sort": None, "app": None, "ignoreMaxListHint": None},
    {"sort": 16, "app": "tags", "ignoreMaxListHint": True},
    {"sort": "4"}, {"app": True}, {"ignoreMaxListHint": "true"},
]
FILES = {DOC: Path(BOX, DOC + ".sy"), CHILD: Path(BOX, DOC, CHILD + ".sy")}
LABELS = {
    DOC: [OLD, "Plan/Day2", "Planner"],
    P1: [OLD, OLD, "Plan/Day10", "AT&T/<Demo>"],
    P2: ["Plan/Day2/Deep", "Planner"],
    CHILD: ["Plan/Day10", "Inbox"],
    CP: [OLD, "Plan/Day2", "Plan/Day2/Deep"],
}


def timestamps(i):
    return {name: 1700000000000 + 100 * list(LABELS).index(i) + offset
            for offset, name in enumerate(LABELS[i])}


def seed(data):
    def props(i):
        raw = json.dumps(timestamps(i), separators=(",", ":"))
        raw = raw.replace("&", r"\u0026").replace("<", r"\u003c").replace(">", r"\u003e")
        return {"id": i, "updated": i[:14],
                DATES: escape(raw).replace("{", "&#123;").replace("}", "&#125;")}

    def block(i):
        children = [{"Type": "NodeText", "Data": "正文 #Plan#"}]
        for label in LABELS[i]:
            style = "tag strong" if i == P2 and label.endswith("Deep") else "tag"
            children.extend([{"Type": "NodeText", "Data": " "},
                             {"Type": "NodeTextMark", "TextMarkType": style,
                              "TextMarkTextContent": escape(label)}])
        return {"Type": "NodeParagraph", "ID": i, "Properties": props(i), "Children": children}

    conf = data / BOX / ".siyuan/conf.json"
    conf.parent.mkdir(parents=True)
    conf.write_text(json.dumps({"name": "标签测试", "closed": False}), encoding="utf-8")
    for doc, title, blocks in [(DOC, "父文档", [P1, P2]), (CHILD, "子文档", [CP])]:
        path = data / FILES[doc]
        path.parent.mkdir(parents=True, exist_ok=True)
        root = {"ID": doc, "Spec": "2", "Type": "NodeDocument",
                "Properties": dict(props(doc), title=title, type="doc", tags=",".join(LABELS[doc])),
                "Children": [block(i) for i in blocks]}
        path.write_text(json.dumps(root, ensure_ascii=False), encoding="utf-8")


def api(base, endpoint, **body):
    payload = post(base, endpoint, body)
    if payload["code"] != 0:
        raise AssertionError((endpoint, body, payload))
    return payload["data"]


def stage_labels(i, stage):
    labels = LABELS[i][:]
    if stage != "source" and i == DOC:
        labels.append(CREATED)
    if stage in {"renamed", "removed"}:
        labels = [NEW + label[len(OLD):] if label == OLD or label.startswith(OLD + "/")
                  else label for label in labels]
    if stage == "removed":
        labels = [name for name in labels if name != NEW]
    return labels


def check_storage(data, stage, created, base=None):
    for doc, relative in FILES.items():
        root = json.loads((data / relative).read_bytes())
        assert root["ID"] == doc and root["Type"] == "NodeDocument"
        assert [b["ID"] for b in root["Children"]] == ([P1, P2] if doc == DOC else [CP])
        for node in [root, *root["Children"]]:
            i, props = node["ID"], node["Properties"]
            assert props["id"] == i
            labels = stage_labels(i, stage)
            if i == doc:
                assert props["tags"] == ",".join(labels), (stage, props)
            else:
                marks = []
                text = ""
                for child in node["Children"]:
                    if child["Type"] == "NodeText":
                        # Lute adds zero-width delimiters around adjacent marks.
                        text += child["Data"].replace("\u200b", "")
                    else:
                        assert child["Type"] == "NodeTextMark", child
                        marks.append((child["TextMarkTextContent"],
                                      sorted(child["TextMarkType"].split())))
                assert text == "正文 #Plan#" + " " * len(LABELS[i]), (stage, i, text)
                expected = [(escape(label), ["strong", "tag"] if i == P2 and label.endswith("Deep")
                             else ["tag"]) for label in labels]
                assert marks == expected, (stage, i, marks, expected)
            original = timestamps(i)
            wanted = {}
            for label in labels:
                old = OLD + label[len(NEW):] if label.startswith(NEW) else label
                wanted[label] = created if old == CREATED else original[old]
            dates = json.loads(unescape(props[DATES]))
            assert dates == wanted, (stage, i, dates, wanted)
            if base is not None:
                attrs = api(base, "attr/getBlockAttrs", id=i)
                assert json.loads(attrs[DATES]) == wanted, (stage, i, attrs, wanted)
                if i == doc:
                    assert attrs["tags"] == ",".join(labels), (stage, i, attrs)


def normalize_counts(nodes, reverse):
    # Native modes 7 and 8 compare counts only. A Go map supplies the initial
    # order, so labels can move within ties. Keep count order strict.
    counts = [node["count"] for node in nodes]
    assert counts == sorted(counts, reverse=reverse), counts
    for node in nodes:
        if node["children"]:
            normalize_counts(node["children"], reverse)
    nodes[:] = [n for _, tied in groupby(nodes, key=lambda row: row["count"])
                for n in sorted(tied, key=lambda row: row["label"])]


def check_queries(stage, reference, replies):
    for body, expected, actual in zip(CASES, reference, replies, strict=True):
        mode = body.get("sort")
        if mode in (7, 8):
            for answer in (expected, actual):
                if answer["code"] == 0:
                    normalize_counts(answer["data"], mode == 8)
        diff = list(differences(expected, actual))
        if diff:
            raise AssertionError((stage, body, diff))


def native_queries(base, stage):
    results = [post(base, "tag/getTag", body) for body in CASES]
    assert [r["code"] for r in results] == [0] * (len(CASES) - 3) + [-1] * 3, results
    frequencies = Counter(label for i in LABELS for label in stage_labels(i, stage))
    found = {}

    def walk(items, prefix, depth):
        for node in items:
            label = prefix + node["name"]
            assert node["label"] == escape(label), node
            assert node["depth"] == depth and node["type"] == "tag"
            assert label not in found
            found[label] = node["count"]
            if node["children"]:
                walk(node["children"], label + "/", depth + 1)

    walk(results[0]["data"], "", 0)
    paths = {"/".join(tag.split("/")[:i]) for tag in frequencies
             for i in range(1, len(tag.split("/")) + 1)}
    assert found == {tag: frequencies[tag] for tag in paths}, (stage, found, frequencies)
    return results


def native_stages(folder, saves, args):
    data = folder / "workspace/data"
    seed(data)
    answers = {}
    with kernel_api(folder, args.app, args.kernel.resolve()) as base:
        for stage in ("source", "created", "renamed", "removed"):
            if stage == "source":
                created = None
            elif stage == "created":
                tags = ",".join(stage_labels(DOC, stage))
                api(base, "attr/setBlockAttrs", id=DOC, attrs={"tags": tags})
            elif stage == "renamed":
                api(base, "tag/renameTag", oldLabel=OLD, newLabel=NEW)
            elif stage == "removed":
                api(base, "tag/removeTag", label=NEW)
            api(base, "sqlite/flushTransaction")
            if stage == "created":
                attrs = api(base, "attr/getBlockAttrs", id=DOC)
                created = json.loads(attrs[DATES])[CREATED]
                assert type(created) is int and created > 1700000000402
            answers[stage] = native_queries(base, stage)
            check_storage(data, stage, created, base)
            shutil.copytree(data / BOX, saves / stage / BOX)
    return answers, created


def rust(*args):
    output = subprocess.check_output([
        "cargo", "run", "--locked", "--offline", "--no-default-features",
        "--example", "tag_interop", "--", *args], cwd=ROOT, input=json.dumps(CASES).encode())
    return json.loads(output)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--app", type=Path, default=ROOT.parent / "siyuanVIP/app")
    parser.add_argument("--kernel", type=Path, default=ROOT.parent / ".siyuan-dev/SiYuan-Kernel")
    args = parser.parse_args()
    with tempfile.TemporaryDirectory(prefix="obobsang-tags-") as tmp:
        snapshots, out = Path(tmp) / "native", Path(tmp) / "rust"
        with tempfile.TemporaryDirectory(dir=tmp) as run:
            reference, created = native_stages(Path(run), snapshots, args)
        print("SiYuan created a timestamped document tag, renamed a hierarchy and removed one label.")

        readback = rust("--readback", *(snapshots / stage for stage in reference))
        for stage, answers in zip(reference, readback, strict=True):
            check_queries(stage, reference[stage], answers)

        answers = rust(snapshots / "created", out)
        check_queries("created", reference["created"], answers["created"])
        for export, stage in (("renamed", "renamed"), ("removed", "removed"),
                              ("undo-rename", "created"), ("undo-remove", "renamed")):
            check_storage(out / export, stage, created)
            check_queries(export, reference[stage], answers[export])
            with tempfile.TemporaryDirectory(dir=tmp) as run:
                folder = Path(run)
                data = folder / "workspace/data"
                shutil.copytree(out / export, data)
                with kernel_api(folder, args.app, args.kernel.resolve()) as base:
                    check_storage(data, stage, created, base)
                    opened = native_queries(base, stage)
                    check_queries(export, opened, answers[export])
            print(f"{export} verified exact labels, counts, nested order and creation times.")
        print(f"Both readers matched across {len(CASES)} getTag request bodies.")


if __name__ == "__main__":
    main()
