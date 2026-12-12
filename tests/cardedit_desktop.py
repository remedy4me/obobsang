"""Run python3 tests/cardedit_desktop.py <desktop binary built with --features smoke>."""
import json
import os
from pathlib import Path
import sqlite3
import subprocess
import sys
import tempfile


def exercise(binary, root):
    data = root / "workspace/data"
    box = data / "20261027110000-box0001"
    (box / ".siyuan").mkdir(parents=True)
    (box / ".siyuan/conf.json").write_text(json.dumps({"name": "闪卡测试", "closed": False}))
    for index, values in enumerate([["红色行星", "火星"], ["Mars", "赤色"]]):
        doc = f"2026102711010{index}-doc0001"
        blocks = []
        for k, value in enumerate(values):
            key = f"2026102711020{index*2+k}-qa00001"
            blocks.append({"ID": key, "Type": "NodeParagraph", "Properties": {"id": key},
                           "Children": [{"Type": "NodeText", "Data": value}]})
        record = {"ID": doc, "Type": "NodeDocument", "Spec": "2",
                  "Properties": {"id": doc, "title": f"Sample {index}", "type": "doc"}, "Children": blocks}
        (box / f"{doc}.sy").write_text(json.dumps(record, ensure_ascii=False))
    originals = {f: f.read_bytes() for f in data.rglob("*") if f.is_file()}
    env = dict(os.environ, XDG_DATA_HOME=str(root / "profile"), XDG_CACHE_HOME=str(root / "cache"),
               XDG_CONFIG_HOME=str(root / "config"), OBOBSANG_PROFILE=str(root / "release-guard"),
               OBOBSANG_TEST_CARD_EDIT=str(data))
    result = subprocess.run([binary], env=env, timeout=45, stdout=subprocess.PIPE,
                            stderr=subprocess.STDOUT, text=True)
    if result.returncode or "desktop smoke passed" not in result.stdout:
        raise RuntimeError(result.stdout)
    assert {f: f.read_bytes() for f in data.rglob("*") if f.is_file()} == originals
    db, = (root / "profile").glob("*/isolated-smoke/notes.sqlite")
    with sqlite3.connect(db.as_uri() + "?mode=ro", uri=True) as conn:
        rows = conn.execute("SELECT data,edited FROM resources WHERE path GLOB 'storage/riff/v2/writers/*/segments/*.json'").fetchall()
        assert rows and all(not original and edited for original, edited in rows)
        changes = [change for _, edited in rows for batch in json.loads(edited)["batches"]
                   for change in batch["changes"]]
        actions = [c["event"]["payload"]["action"] for c in changes
                   if c.get("event", {}).get("eventType") == "cardStateChanged"]
        assert sorted(actions) == ["bury", "remove", "resume", "suspend", "unbury"], actions
        assert sum(c.get("revision", {}).get("entityType") == "cardSource" for c in changes) == 3
    conn.close()
    print("Verified desktop QA authoring, multi-document answers, direction change and management")


if __name__ == "__main__":
    with tempfile.TemporaryDirectory(prefix="obobsang-cardedit-") as directory:
        exercise(Path(sys.argv[1]).resolve(strict=True), Path(directory))
