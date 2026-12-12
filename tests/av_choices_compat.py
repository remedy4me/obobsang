"""Edit a temporary copy of the guide's Books database and read it in SiYuan.

Usage follows tests/interop.py. The default port is assigned by the OS.
"""
import argparse
import http.client
import json
import os
from pathlib import Path
import shutil
import socket
import subprocess
import tempfile
import time

ROOT = Path(__file__).resolve().parents[1]
BOOK = "20210808180117-czj9bvb"
AV = "20240208155918-uylgwbj"
STATUS = "20261025000000-status1"
EXPECTED = {
    "三体": {"select": [("已完成", "6")], "mSelect": [("科幻", "1"), ("获奖", "4")]},
    "海底两万里": {"select": [("待审核", "2")], "mSelect": []},
    "流浪地球": {"select": [], "mSelect": [("改编", "8"), ("科幻", "1")]},
}


def stage(app, source):
    # The guide supplies a populated multi-select and a separate empty
    # single-select. Combine them in the copy, retaining real row and view IDs.
    box = source / BOOK
    shutil.copytree(app / "guide" / BOOK, box)
    avs = box / "storage/av"
    path = avs / f"{AV}.json"
    books = json.loads(path.read_text())
    other = json.loads((avs / "20251230141609-2kvghrg.json").read_text())
    status = next(k for k in other["keyValues"] if k["key"]["type"] == "select")
    status["key"].update(id=STATUS, name="状态", options=[
        {"name": "待审核", "color": "2"}, {"name": "已完成", "color": "6"}])
    types = {k["key"]["type"]: k for k in books["keyValues"]}
    rows = {v["blockID"]: v["block"]["content"] for v in types["block"]["values"]}
    genres = types["mSelect"]
    genres["key"]["options"].extend([
        {"name": "获奖", "color": "4"}, {"name": "改编", "color": "8"}])
    # Exercise replacement, clearing and creation of missing cells for both types.
    status["values"] = [
        dict(v, id=f"20261025000000-value{i:02}", keyID=STATUS, type="select",
             mSelect=[{"content": "待审核", "color": "2"}])
        for i, v in enumerate(genres["values"]) if rows[v["blockID"]] != "海底两万里"
    ]
    genres["values"] = [v for v in genres["values"] if rows[v["blockID"]] != "流浪地球"]
    books["keyValues"].append(status)
    view = next(v for v in books["views"] if v["type"] == "table")
    view["table"]["columns"].append({"id": STATUS, "hidden": False})
    path.write_text(json.dumps(books, ensure_ascii=False))
    return rows, view["id"], [status, genres]


def pairs(values, field):
    return [(item[field], item["color"]) for item in values or []]


def check_cells(rows, keys, actual):
    fields = {f["key"]["id"]: f for f in actual["keyValues"]}
    for initial in keys:
        key = initial["key"]
        kind = key["type"]
        field = fields[key["id"]]
        assert field["key"]["type"] == kind
        assert pairs(field["key"]["options"], "name") == pairs(key["options"], "name")
        old = {v["blockID"]: v["id"] for v in initial["values"]}
        values = {v["blockID"]: v for v in field["values"]}
        assert len(field["values"]) == len(rows) and values.keys() == rows.keys()
        for row, name in rows.items():
            cell = values[row]
            assert cell["keyID"] == key["id"] and cell["type"] == kind, cell
            assert cell["id"] and (row not in old or cell["id"] == old[row]), cell
            assert pairs(cell.get("mSelect"), "content") == EXPECTED[name][kind], cell


def check_kernel(port, process, rows, view, keys):
    def post(endpoint, **body):
        conn = http.client.HTTPConnection("127.0.0.1", port, timeout=5)
        try:
            conn.request("POST", "/api/" + endpoint, json.dumps(body),
                         {"Content-Type": "application/json"})
            result = json.load(conn.getresponse())
            assert result["code"] == 0, result
            return result["data"]
        finally:
            conn.close()

    for _ in range(180):
        assert process.poll() is None, "SiYuan kernel exited during boot"
        try:
            if post("system/bootProgress")["progress"] == 100:
                break
        except (ConnectionError, http.client.RemoteDisconnected):
            pass
        time.sleep(0.5)
    else:
        raise TimeoutError("SiYuan kernel did not finish booting")
    document = post("av/getAttributeView", id=AV)["av"]
    check_cells(rows, keys, document)
    rendered = post("av/renderAttributeView", id=AV, viewID=view, createIfNotExist=False)
    assert rendered["viewID"] == view and rendered["viewType"] == "table"
    table = rendered["view"]
    columns = {col["id"]: i for i, col in enumerate(table["columns"])}
    assert {row["id"] for row in table["rows"]} == rows.keys()
    for row in table["rows"]:
        name = rows[row["id"]]
        for field in keys:
            key = field["key"]
            cell = row["cells"][columns[key["id"]]]
            assert cell["valueType"] == key["type"], cell
            values = (cell["value"] or {}).get("mSelect")
            assert pairs(values, "content") == EXPECTED[name][key["type"]], cell
    print(f"SiYuan {post('system/version')} at 127.0.0.1:{port}: "
          "select and mSelect edits, colors and cleared cells passed")


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("app", type=Path)
    parser.add_argument("kernel", type=Path)
    parser.add_argument("--port", type=int, default=0)
    args = parser.parse_args()
    if args.port == 6806:
        parser.error("6806 is reserved for the user's instance")
    with tempfile.TemporaryDirectory() as tmp:
        folder = Path(tmp)
        home, workspace = folder / "home", folder / "workspace"
        home.mkdir()
        workspace.mkdir()
        data = workspace / "data"
        app = args.app.resolve()
        staged = folder / "source"
        rows, view, keys = stage(app, staged)
        subprocess.run(["cargo", "run", "--locked", "--no-default-features",
                        "--example", "av_choices_interop", "--", staged, data],
                       cwd=ROOT, check=True)
        check_cells(rows, keys, json.loads((data / "storage/av" / f"{AV}.json").read_text()))
        # Reject occupied ports before making any API request. Disable the
        # kernel's additional fixed-port proxy even when using a random port.
        with socket.socket() as probe:
            probe.bind(("127.0.0.1", args.port))
            port = probe.getsockname()[1]
        command = [args.kernel.resolve(), "serve", "--mode=dev", "--fixed-port=false",
                   f"--port={port}", f"--home-dir={home}", f"--workspace={workspace}", f"--wd={app}"]
        with (folder / "kernel.log").open("wb") as log:
            proc = subprocess.Popen(command, cwd=folder, env=dict(os.environ, HOME=str(home)),
                                    stdout=log, stderr=subprocess.STDOUT)
            try:
                check_kernel(port, proc, rows, view, keys)
            finally:
                proc.terminate()
                try:
                    proc.wait(timeout=20)
                except subprocess.TimeoutExpired:
                    proc.kill()
                    proc.wait()


if __name__ == "__main__":
    main()
