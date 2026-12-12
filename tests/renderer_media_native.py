"""Called by the ignored Rust test. Contains no network targets beyond the disposable kernel."""
import json
import os
from pathlib import Path
import re
import subprocess
import sys
import urllib.request
from api_native import ROOT, BOX, DOC, P1, kernel_api, post
from dom_tokens import DOM

app = Path(os.environ.get("OBOBSANG_APP", ROOT.parent / "siyuanVIP/app")).resolve()
kernel = Path(os.environ.get("OBOBSANG_KERNEL", ROOT.parent / ".siyuan-dev/SiYuan-Kernel")).resolve()
folder = Path(sys.argv[1]).resolve()
report = json.loads((folder / "rust.json").read_text())


def generate(response):
    return subprocess.check_output(["node", ROOT / "tests/renderer_media_native.mjs", app],
                                   input=json.dumps(response), text=True)


def upload(base):
    boundary = "----WebKitFormBoundaryUniqueFixture"
    body = bytearray()
    for name in ["ocr-eng.png", "ocr-mixed.png"]:
        body.extend(f'--{boundary}\r\nContent-Disposition: form-data; name="file[]"; filename="image.png"\r\n'
                    'Content-Type: image/png\r\n\r\n'.encode())
        body.extend((ROOT / "tests/fixtures" / name).read_bytes() + b"\r\n")
    body.extend(f'--{boundary}\r\nContent-Disposition: form-data; name="id"\r\n\r\n{DOC}\r\n--{boundary}--\r\n'.encode())
    req = urllib.request.Request(base + "asset/upload", bytes(body), {"Content-Type": "multipart/form-data; boundary=" + boundary})
    client = urllib.request.build_opener(urllib.request.ProxyHandler({}))
    with client.open(req, timeout=15) as response:
        return json.load(response)


with kernel_api(folder, app, kernel) as api:
    native = upload(api)
    success = native["data"]["succFiles"]
    translated = json.dumps(native)
    for a, b in zip(success, report["response"]["data"]["succFiles"], strict=True):
        assert re.fullmatch(r"assets/image-\d{14}-[a-z0-9]{7}\.png", a["path"])
        translated = translated.replace(a["path"], b["path"])
    assert json.loads(translated) == report["response"]
    assert generate(report["response"]) == report["image"]
    old = post(api, "block/getBlockDOM", dict(id=P1))["data"]["dom"]
    html = old.replace("文字", generate(native))
    result = post(api, "transactions", dict(app="test", session="paste", reqId=1721192242354, transactions=[
        dict(doOperations=[dict(id=P1, action="update", data=html)],
             undoOperations=[dict(id=P1, action="update", data=old)])]))
    assert result["code"] == 0, result
    assert post(api, "sqlite/flushTransaction", {})["code"] == 0
    dom = post(api, "block/getBlockDOM", dict(id=P1))["data"]["dom"]
    dom = dom.replace(success[0]["path"], report["response"]["data"]["succFiles"][0]["path"])
    assert DOM(dom).parts == DOM(report["dom"]).parts, (dom, report["dom"])
print("SiYuan upload envelope, first-party paste markup and saved image DOM matched")
