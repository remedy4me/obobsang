"""Cross-check native tag-sort.json and Rust exports in disposable workspaces.

Run python3 tests/tag_order_compat.py. Both editors replay the same moves.
Saved slots are created through SiYuan's public API, including the slots of
labels that disappear and later become visible again.
"""

import argparse
from html import unescape
import json
from pathlib import Path
import shutil
import subprocess
import sys
import tempfile

sys.dont_write_bytecode = True
from api_native import BOX, CHILD, ROOT, differences, kernel_api, post
from tag_compat import api, seed

SORT_FILE = Path(".siyuan/tag-sort.json")
BASE = ["Plan/Day10", "Inbox", "Plan/Day3/Sub2", "Plan/Day3/Sub10", "AT&T/Ref"]
HIDDEN = ["Hidden", "Plan/Hidden"]
CURRENT = BASE + ["New10", "New2", "Plan/Day12", "Plan/Day4", "AT&T/Z"]
MOVES = [
    ("New10", "AT&T", "before"),
    ("Plan/Day2", "Plan/Day3", "after"),
    ("AT&T/<Demo>", "AT&T/Ref", "before"),
    ("Plan/Day3/Sub10", "Plan/Day3/Sub2", "before"),
]


def read(base):
    def walk(nodes):
        for node in nodes:
            yield unescape(node["label"])
            yield from walk(node["children"] or [])

    natural = post(base, "tag/getTag", {"sort": 4})
    manual = post(base, "tag/getTag", {"sort": 6})
    assert natural["code"] == manual["code"] == 0, (natural, manual)
    return {"natural": natural, "manual": manual, "labels": list(walk(manual["data"]))}


def set_tags(base, labels):
    api(base, "attr/setBlockAttrs", id=CHILD, attrs={"tags": ",".join(labels)})
    api(base, "sqlite/flushTransaction")


def move(base, label, target, position):
    api(base, "tag/reorderTag", label=label, target=target, position=position)


def native_order(folder, blank, source, args):
    data = folder / "workspace/data"
    seed(data)
    order = data / SORT_FILE
    reference = {}

    def snapshot(name):
        reference[name] = (read(base), order.read_bytes())

    with kernel_api(folder, args.app, args.kernel.resolve()) as base:
        set_tags(base, BASE + HIDDEN)
        before = read(base)
        assert before["natural"] == before["manual"] and not order.exists()
        reference["automatic"] = (before, None)
        shutil.copytree(data / BOX, blank / BOX)
        move(base, "Planner", "AT&T", "before")
        snapshot("created")
        move(base, "Plan/Day3", "Plan/Hidden", "after")
        move(base, "AT&T/Ref", "AT&T/<Demo>", "before")
        saved = order.read_bytes()
        assert json.loads(saved) == {"version": 1, "groups": {
            "": ["Planner", "AT&T", "Hidden", "Inbox", "Plan"],
            "Plan/": ["Plan/Day2", "Plan/Day10", "Plan/Hidden", "Plan/Day3"],
            "AT&T/": ["AT&T/Ref", "AT&T/<Demo>"],
        }}

        # New unranked siblings follow ranked items in natural numeric order.
        set_tags(base, CURRENT)
        for label, target in [("Plan/Day2", "Planner"), ("Hidden", "AT&T")]:
            blocked = post(base, "tag/reorderTag",
                           {"label": label, "target": target, "position": "before"})
            assert blocked["code"] != 0
        move(base, "Planner", "AT&T", "before")
        assert order.read_bytes() == saved
        snapshot("initial")
        initial = reference["initial"][0]
        assert initial["labels"][-4:] == ["Plan/Day4", "Plan/Day12", "New2", "New10"]
        assert initial["labels"][0] == "Planner"
        assert initial["natural"]["data"][0]["name"] == "AT&T"
        shutil.copytree(data / BOX, source / BOX)
        (source / SORT_FILE).parent.mkdir()
        shutil.copyfile(order, source / SORT_FILE)

        for i, args_for_move in enumerate(MOVES):
            move(base, *args_for_move)
            snapshot(f"move-{i}")
        snapshot("moved")
        groups = json.loads(order.read_bytes())["groups"]
        assert groups[""][2] == "Hidden" and groups["Plan/"][2] == "Plan/Hidden"
        assert groups["Plan/Day3/"] == ["Plan/Day3/Sub10", "Plan/Day3/Sub2"]
        assert groups["AT&T/"] == ["AT&T/<Demo>", "AT&T/Ref", "AT&T/Z"]

        # Reintroducing hidden tags must put them back into the saved slots.
        set_tags(base, CURRENT + HIDDEN)
        revealed = read(base)
        assert [node["name"] for node in revealed["manual"]["data"]][2] == "Hidden"
        set_tags(base, CURRENT)
        api(base, "tag/renameTag", oldLabel="Plan", newLabel="Work")
        snapshot("rename")
        assert json.loads(order.read_bytes())["groups"]["Work/"][2] == "Work/Hidden"
        api(base, "tag/renameTag", oldLabel="Work", newLabel="Plan")
        snapshot("undo-rename")
        assert reference["undo-rename"] == reference["moved"]
        api(base, "tag/removeTag", label="Plan")
        snapshot("remove")
        removed = json.loads(order.read_bytes())["groups"]
        assert "Plan" not in removed[""] and removed["Plan/"] == groups["Plan/"]
        parent = reference["remove"][0]["manual"]["data"][-1]
        assert parent["name"] == "Plan" and parent["count"] == 0 and parent["children"]
        reference["undo-remove"] = reference["moved"]
    return reference, revealed


def compare(name, expected, actual):
    diff = list(differences(expected, actual))
    if diff:
        raise AssertionError((name, diff))


def files(folder):
    return {p.relative_to(folder): p.read_bytes() for p in folder.rglob("*")
            if p.is_file() and p.relative_to(folder) != SORT_FILE}


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--app", type=Path, default=ROOT.parent / "siyuanVIP/app")
    parser.add_argument("--kernel", type=Path, default=ROOT.parent / ".siyuan-dev/SiYuan-Kernel")
    args = parser.parse_args()
    with tempfile.TemporaryDirectory(prefix="obobsang-tag-order-") as tmp:
        blank, source, out = Path(tmp) / "blank", Path(tmp) / "source", Path(tmp) / "rust"
        with tempfile.TemporaryDirectory(dir=tmp) as folder:
            reference, revealed = native_order(Path(folder), blank, source, args)
        print("SiYuan created native partial rankings and preserved hidden positions.")
        original = files(blank), files(source)
        results = json.loads(subprocess.check_output([
            "cargo", "run", "--locked", "--offline", "--no-default-features",
            "--example", "tag_order_interop", "--", blank, source, out,
        ], cwd=ROOT, input=json.dumps(MOVES).encode()))
        assert original == (files(blank), files(source))
        assert not (blank / SORT_FILE).exists()
        assert (source / SORT_FILE).read_bytes() == reference["initial"][1]
        # Moving a tag must affect only the shared ranking file.
        assert files(out / "automatic") == files(out / "created")
        for name in [*(f"move-{i}" for i in range(len(MOVES))), "moved"]:
            assert files(out / name) == files(out / "initial"), name
        assert results.keys() == reference.keys()
        for name, (expected, raw) in reference.items():
            compare(name, expected, results[name])
            path = out / name / SORT_FILE
            actual = path.read_bytes() if path.exists() else None
            assert actual == raw, (name, raw, actual)
        print(f"All {len(results)} states matched both getTag modes and the exact native JSON bytes.")
        for name in ("created", "moved", "rename", "undo-rename", "remove", "undo-remove"):
            with tempfile.TemporaryDirectory(dir=tmp) as run:
                folder = Path(run)
                shutil.copytree(out / name, folder / "workspace/data")
                with kernel_api(folder, args.app, args.kernel.resolve()) as base:
                    compare(name, reference[name][0], read(base))
                    if name == "moved":
                        set_tags(base, CURRENT + HIDDEN)
                        compare("revealed", revealed, read(base))
        print("SiYuan reopened all six exports, including both restored orders.")


if __name__ == "__main__":
    main()
