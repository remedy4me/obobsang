"""Compare inert profile appearance data with a disposable Go SiYuan kernel."""
import argparse
from concurrent.futures import ThreadPoolExecutor
import json
from pathlib import Path
import sqlite3
import subprocess
import sys
import tempfile

sys.dont_write_bytecode = True
from api_native import BOX, P1, P2, P3, ROOT, kernel_api, post, differences

GET, SET, PALETTE = ["storage/" + k for k in (
    "getInlineStyles", "setInlineStyles", "setWorkspaceAVPalette")]
LOAD, SAVE, REMOVE = ["snippet/" + k for k in ("getSnippet", "setSnippet", "removeSnippet")]
ALL = {"type": "all", "enabled": 2}
STYLES, SNIPPETS = "storage/inline-styles.json", "snippets/conf.json"
DARK = {"color": "#112233", "backgroundColor": "#cccDDD"}
LIGHT = {"color": " #eeFF00 ", "backgroundColor": "#123456"}
THEME = {"light": LIGHT, "dark": DARK}
FOREGROUND = {"light": {"color": "#00FF00"}, "dark": {"color": "#99cc00"}}
CSS = {"id": "native-css", "type": "css", "name": "静态文字", "enabled": False,
       "content": "p { color: #00ff00; }"}
JS = {"id": "native-js", "type": "js", "name": "代码 & 🌱", "enabled": False,
      "disabledInPublish": True, "content": "// Test < > &\u2028\u2029\nconst test = '标题';"}


def store(folder, name, content):
    f = folder / name
    f.parent.mkdir(exist_ok=True, parents=True)
    f.write_bytes(content if isinstance(content, bytes) else json.dumps(content).encode())


def rust(binary, path, route, body, initialize=False):
    (path / "profile").mkdir(exist_ok=True, parents=True)
    (path / "synthetic-renderer-styles").touch()
    command = [binary] + (["--import"] if initialize else [])
    req = {"path": "/api/" + route, "args": body}
    # A new process on every call also checks persistence and startup reads.
    return json.loads(subprocess.check_output(command, input=json.dumps(req).encode() + b"\n",
                                              cwd=path, timeout=20))


def run(args, folder):
    rust_profile = folder / "rust"
    data = folder / "native/workspace/data"
    store(data, BOX + "/.siyuan/conf.json", {"name": "临时测试"})
    results = {}
    with kernel_api(folder / "native", args.app, args.kernel) as base:
        def check(route, body, code=0):
            original = post(base, route, body)
            actual = rust(args.driver, rust_profile, route, body)
            diff = list(differences(original, actual, route))
            assert not diff, (route, body, diff[:4])
            assert actual["code"] == code, actual
            results[route] = results.get(route, 0) + 1
            return actual["data"]

        check(GET, {})
        check(SET, {}, -1)
        check(SET, {"version": 3, "styles": []}, -1)
        check(SET, {"version": 2, "styles": [None]}, -1)
        check(SET, {"version": 1, "styles": [{"id": "invalid"}]}, -1)
        style = {"id": P1, "name": " 双色 🌱 ", **THEME}
        check(SET, {"version": 2, "styles": [style, style]}, -1)
        check(SET, {"version": 2, "styles": [dict(style, light={"color": "bad"})]}, -1)
        check(SET, {"version": 2, "styles": [dict(style, light={"color": "#ffeeff"})]}, -1)
        saved = check(SET, {
            "version": 2, "app": "synthetic",
            "styles": [style, {"id": P2, "name": "前景", "hidden": True, **FOREGROUND}],
            "builtin": {
                "colors": [{"index": 14, **THEME}, {"index": 1, **FOREGROUND}],
                "styles": [{"id": key, **THEME} for key in ("success", "warning", "info")],
                "hidden": {"color": [13, 2, 2], "backgroundColor": [6, 1],
                           "style1": ["info", "error", "info"], "av": [14, 2]},
            },
            "order": {"color": [P2, "9", P1, "9"], "style1": ["info", P1]},
            "av": {"colors": [{"index": 78, **THEME, "hidden": True}], "order": ["78", "1"]},
        })
        assert saved == check(GET, {})
        check(PALETTE, {"colors": [dict(index=14, **THEME)], "order": []}, -1)
        check(PALETTE, {"colors": [dict(index=15, **FOREGROUND)], "order": []}, -1)
        check(PALETTE, {"colors": [], "order": [], "builtinColors": [{"index": 3}] * 2}, -1)
        assert saved == check(GET, {})
        updated = check(PALETTE, {
            "colors": [dict(index=24, **THEME), dict(index=15, **THEME)],
            "order": ["24", "1", "24", "unknown", "15"],
            "builtinColors": [{"index": 14}, {"index": 3, "customized": True,
                                              "hidden": True, **FOREGROUND}],
        })
        styles = check(SET, {"version": 1, "styles": [dict(style, id=P3)]})
        assert all(styles[k] == updated[k] for k in ("builtin", "av"))
        # A synthetic sibling AV makes deletion of its referenced colour unsafe.
        av = {"id": P1, "spec": 17, "keyValues": [
            {"key": {"id": "select", "type": "select", "options": [{"name": "Used", "color": "15"}]}}]}
        name = "storage/av/" + P1 + ".json"
        store(data, name, av)
        with sqlite3.connect(rust_profile / "profile/notes.sqlite") as conn:
            conn.execute("CREATE TABLE resources(path TEXT, data BLOB, edited BLOB)")
            conn.execute("INSERT INTO resources(path,data) VALUES(?,?)", (name, json.dumps(av).encode()))
        check(PALETTE, {"colors": [], "order": []}, -1)
        assert styles == check(GET, {})
        for args_bad in ({}, {"type": None}, {"type": "", "enabled": 2}, {"type": "all", "enabled": "2"}):
            check(LOAD, args_bad, -1)
        for invalid in ({}, {"snippets": [{}]}, {"snippets": [None]},
                        {"snippets": [dict(CSS, content="</style>")]}):
            check(SAVE, invalid, -1)
        initial = check(LOAD, ALL)
        check(SAVE, {"snippets": [CSS, JS], "revision": initial["revision"]})
        first = check(LOAD, ALL)
        check(SAVE, {"snippets": [], "revision": initial["revision"]}, -1)
        for query in (dict(ALL, enabled=1), dict(ALL, enabled=0), dict(ALL, type=" js "),
                      dict(ALL, keyword=" teST "), dict(ALL, keyword="标题"), dict(ALL, type="css")):
            assert check(LOAD, query)["revision"] == first["revision"]
        check(REMOVE, {"id": "missing"})
        assert check(REMOVE, {"id": " native-css "}) == first["snippets"][0]
        second = check(LOAD, ALL)
        check(SAVE, {"snippets": [JS, CSS], "revision": second["revision"]})
        snippets = check(LOAD, ALL)
        check("setting/setSnippet", {"enabledJS": False, "enabledCSS": False})
        assert snippets["revision"] != first["revision"]
        # Enabled imports intentionally differ: Rust never tells the renderer
        # to execute them. Only the native kernel, no browser, sees this data.
        native_files = {key: (data / key).read_bytes() for key in (STYLES, SNIPPETS)}
        for key, content in native_files.items():
            store(folder / "import/copy/data", key, content)
        assert rust(args.driver, folder / "import", GET, {}, True)["data"] == styles
        assert rust(args.driver, folder / "import", LOAD, ALL)["data"] == snippets
        assert all((data / k).read_bytes() == v for k, v in native_files.items())
        assert post(base, SAVE, {"snippets": [dict(JS, enabled=True)]})["code"] == 0
        store(folder / "disabled/copy/data", SNIPPETS, (data / SNIPPETS).read_bytes())
        disabled = rust(args.driver, folder / "disabled", LOAD, ALL, True)["data"]["snippets"]
        assert disabled == [JS]
        assert rust(args.driver, folder / "disabled", LOAD, dict(ALL, enabled=1))["data"]["snippets"] == []

    # A second real kernel reads the native document shapes returned by Rust.
    saved = folder / "reader/workspace/data"
    store(saved, BOX + "/.siyuan/conf.json", {"name": "临时回读"})
    store(saved, STYLES, styles)
    store(saved, SNIPPETS, snippets["snippets"])
    with kernel_api(folder / "reader", args.app, args.kernel) as base:
        assert post(base, GET, {})["data"] == styles
        assert post(base, LOAD, ALL)["data"] == snippets
    # Two independent driver processes attempt to edit one saved revision.
    def replace(item):
        body = {"revision": snippets["revision"], "snippets": [item]}
        return rust(args.driver, rust_profile, SAVE, body)
    with ThreadPoolExecutor(max_workers=2) as pool:
        edits = list(pool.map(replace, (JS, CSS)))
    assert sorted(e["code"] for e in edits) == [-1, 0], edits
    assert next(e["msg"] for e in edits if e["code"]) == "snippet revision conflict"
    winner = JS if edits[0]["code"] == 0 else dict(CSS, disabledInPublish=False)
    assert rust(args.driver, rust_profile, LOAD, ALL)["data"]["snippets"] == [winner]
    return {"matching_calls": sum(results.values()), "routes": results,
            "native_import": True, "forced_disabled": True, "native_readback": True,
            "cross_process_conflict": True}


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("driver", type=Path)
    parser.add_argument("--app", type=Path, default=ROOT.parent / "siyuanVIP/app")
    parser.add_argument("--kernel", type=Path, default=ROOT.parent / ".siyuan-dev/SiYuan-Kernel")
    parser.add_argument("--report", type=Path)
    args = parser.parse_args()
    args.driver = args.driver.resolve()
    with tempfile.TemporaryDirectory(prefix="renderer-styles-") as directory:
        result = run(args, Path(directory))
    print(result)
    if args.report:
        with args.report.open("x", encoding="utf-8") as stream:
            json.dump(result, stream, indent=2)
            stream.write("\n")
