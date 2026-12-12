"""python3 tests/card_round_desktop.py <obobsang built with --features smoke>"""
import json
import os
from pathlib import Path
import sqlite3
import subprocess
import sys
import tempfile


def exercise(binary, root):
    data = root / "workspace/data"
    for i in range(2):
        book = data / f"20261210000000-box000{i}"
        (book / ".siyuan").mkdir(parents=True)
        (book / ".siyuan/conf.json").write_text(json.dumps({"name": f"学科{i}", "closed": False}))
        doc, block = f"20261211000000-doc000{i}", f"20261212000000-blk000{i}"
        source = {"ID": doc, "Spec": "2", "Type": "NodeDocument",
                  "Properties": {"id": doc, "title": f"问题{i}", "type": "doc"},
                  "Children": [{"ID": block, "Type": "NodeParagraph", "Properties": {"id": block},
                                "Children": [{"Type": "NodeText", "Data": f"答案{i}"}]}]}
        (book / f"{doc}.sy").write_text(json.dumps(source, ensure_ascii=False))
    original = {p: p.read_bytes() for p in data.rglob("*") if p.is_file()}
    env = dict(os.environ, XDG_DATA_HOME=str(root / "profile"), XDG_CACHE_HOME=str(root / "cache"),
               XDG_CONFIG_HOME=str(root / "config"), OBOBSANG_PROFILE=str(root / "release-guard"))
    for phase in (str(data), "resume"):
        env["OBOBSANG_TEST_CARD_ROUND"] = phase
        result = subprocess.run([binary], env=env, timeout=65, stdout=subprocess.PIPE,
                                stderr=subprocess.STDOUT, text=True)
        if result.returncode or "desktop smoke passed" not in result.stdout:
            raise RuntimeError(result.stdout)
        assert {p: p.read_bytes() for p in data.rglob("*") if p.is_file()} == original
        db, = (root / "profile").glob("*/isolated-smoke/notes.sqlite")
        with sqlite3.connect(db.as_uri() + "?mode=ro", uri=True) as conn:
            rows = conn.execute("SELECT data,edited FROM resources WHERE path GLOB "
                                "'storage/riff/v2/writers/*/segments/*.json' ORDER BY path").fetchall()
            assert rows and all(not old and new for old, new in rows)
            changes = [c for _, new in rows for batch in json.loads(new)["batches"] for c in batch["changes"]]
            sessions = [c["revision"]["payload"] for c in changes
                        if c.get("revision", {}).get("entityType") == "studySession"]
            events = [c["event"]["eventType"] for c in changes if "event" in c]
            assert len(sessions[0]["cardIDs"]) == 2
            assert [s["status"] for s in sessions] == (["active", "completed"] if phase == "resume" else ["active"])
            assert events.count("reviewUndone") == 1 and events.count("review") == (3 if phase == "resume" else 2)
        conn.close()
    print("Verified two-book desktop study, undo, restart, resume and completion")


if __name__ == "__main__":
    with tempfile.TemporaryDirectory(prefix="obobsang-card-round-") as tmp:
        exercise(Path(sys.argv[1]).resolve(strict=True), Path(tmp))
