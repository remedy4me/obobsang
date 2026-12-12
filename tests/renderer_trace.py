"""Replay a local Protyle text transaction trace against its synthetic seed."""
import argparse
import json
import html
import re
import os
from pathlib import Path
import subprocess
import tempfile

parser = argparse.ArgumentParser(description=__doc__)
parser.add_argument("doc", type=Path)
parser.add_argument("log", type=Path)
args = parser.parse_args()
doc = json.loads(args.doc.read_text(encoding="utf-8"))
cases = []
undo, redo = [], []
for line in args.log.read_text(encoding="utf-8").splitlines():
    if not line.startswith("BODY /api/transactions"):
        continue
    _, path, payload = line.split(" ", 2)
    body = json.loads(payload)
    case = {"body": body, "dom": {}, "deleted": []}
    if path == "/api/transactions":
        [tx] = body["transactions"]
        operations = tx["doOperations"]
        undo.append(tx)
        redo.clear()
    else:
        if body["rootID"] != doc["ID"]:
            break  # Ctrl+N opens a different editor binding
        case["path"] = path
        if path.endswith("/undo"):
            redo.append(undo.pop())
            operations = redo[-1]["undoOperations"]
        elif path.endswith("/redo"):
            undo.append(redo.pop())
            operations = undo[-1]["doOperations"]
        elif path.endswith("/undoState"):
            case["state"] = [bool(undo), bool(redo)]
            operations = []
        else:
            raise ValueError(path)
    for operation in operations:
        action, key = operation["action"], operation["id"]
        if action in {"update", "insert"}:
            dom = operation["data"].replace("<wbr>", "").replace(' data-editing="true"', "")
            case["dom"][key] = dom
        elif action == "delete":
            case["deleted"].append(key)
        elif action == "setDocTitle":
            case["plain"] = html.unescape(re.sub("<[^>]*>", "", operation["data"]["blockDOM"]))
        else:
            raise ValueError(action)
    cases.append(case)
assert cases
with tempfile.TemporaryDirectory() as folder:
    trace = Path(folder) / "trace.json"
    trace.write_text(json.dumps(dict(doc=doc, cases=cases)), encoding="utf-8")
    subprocess.run(["cargo", "test", "--offline", "--locked", "--no-default-features",
                    "--features", "server", "--test", "renderer_transactions", "native_replay",
                    "--", "--ignored", "--exact"], check=True, cwd=Path(__file__).resolve().parents[1],
                   env=dict(os.environ, OBOBSANG_PROTYLE_TRACE=str(trace)))
print(f"Replayed {len(cases)} text transaction and history requests with exact readbacks")
