"""Create a disposable copy of the Chinese guide with an empty date column."""
import argparse
import json
from pathlib import Path
import shutil
import tempfile

BOOK = "20210808180117-czj9bvb"
BOOKS = "20240208155918-uylgwbj"
COLUMN = "20261212000500-avdate1"


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("guide", type=Path, help="original app/guide directory")
    args = parser.parse_args()
    source = args.guide.resolve() / BOOK
    file = Path("storage/av") / f"{BOOKS}.json"
    av = json.loads((source / file).read_bytes())
    if av["id"] != BOOKS or any(f["key"]["id"] == COLUMN for f in av["keyValues"]):
        raise ValueError("Unexpected guide fixture")
    av["keyValues"].append({"key": {"id": COLUMN, "name": "联测日期", "type": "date",
                                   "date": {"autoFillNow": False}}, "values": []})
    for view in av["views"]:
        layout = view["type"]
        key = {"table": "columns", "gallery": "fields"}[layout]
        view[layout][key].append({"id": COLUMN, "hidden": False})
    target = Path(tempfile.mkdtemp(prefix="obobsang-date-")) / BOOK
    shutil.copytree(source, target)
    (target / file).write_text(json.dumps(av, ensure_ascii=False), encoding="utf-8")
    print(target)


if __name__ == "__main__":
    main()
