"""Invoked only from the ignored Rust test, using its disposable workspace."""
import json
import os
from pathlib import Path
import secrets
import sys
import urllib.request
import zipfile

sys.dont_write_bytecode = True
from api_native import kernel_api, post
from notebook_compat import ready

folder = Path(sys.argv[1]).resolve()
app = Path(os.environ["OBOBSANG_PACKAGE_APP"]).resolve()
kernel = Path(os.environ["OBOBSANG_PACKAGE_KERNEL"]).resolve()
data = folder / "workspace/data"
data.mkdir(parents=True)
client = urllib.request.build_opener(urllib.request.ProxyHandler({}))


def upload(base, name, notebook=None):
    boundary = secrets.token_hex(20)
    fields = [] if not notebook else [f'--{boundary}\r\nContent-Disposition: form-data; name="notebook"\r\n\r\n{notebook}\r\n'.encode()]
    fields.append(f'--{boundary}\r\nContent-Disposition: form-data; name="file"; filename="{name}.sy.zip"\r\nContent-Type: application/zip\r\n\r\n'.encode())
    fields.append((folder / f"{name}.sy.zip").read_bytes())
    fields.append(f'\r\n--{boundary}--\r\n'.encode())
    req = urllib.request.Request(base + "import/importSYAuto", b"".join(fields),
                                 {"Content-Type": "multipart/form-data; boundary=" + boundary})
    with client.open(req, timeout=35) as response:
        reply = json.load(response)
    assert reply["code"] == 0, reply
    return reply["data"]


with kernel_api(folder, app, kernel) as base:
    for name in ["book", "tree"]:
        if name == "tree":
            box = post(base, "notebook/createNotebook", {"name": "目标"})["data"]["notebook"]["id"]
            ready(base, box)
            result = upload(base, name, box)
            assert result["type"] == "document", result
        else:
            result = upload(base, name)
            assert result["type"] == "notebook", result
            box = result["notebook"]["id"]
        ready(base, box)
        assert post(base, "sqlite/flushTransaction", {})["code"] == 0
        docs = {json.loads(p.read_bytes())["Properties"]["title"]:p for p in (data / box).rglob("*.sy")}
        assert "根文档" in docs and "子文档" in docs and ("新建" in docs) == (name == "book"), docs
        parent = docs["根文档"]
        assert docs["子文档"].parent == parent.with_suffix("")
        av = next(n for n in json.loads(parent.read_bytes())["Children"] if n["Type"] == "NodeAttributeView")
        av_data = data / "storage/av" / (av["AttributeViewID"] + ".json")
        assert "当前记录" in av_data.read_text(encoding="utf-8"), av_data
        endpoint, target = ("exportNotebookSY", box) if name == "book" else ("exportSY", parent.stem)
        reply = post(base, "export/" + endpoint, {"id": target})
        assert reply["code"] == 0 and reply["data"]["zip"].startswith("/export/"), reply
        archive = folder / f"native-{name}.sy.zip"
        with client.open(base.removesuffix("api/") + reply["data"]["zip"].lstrip("/"), timeout=15) as src:
            archive.write_bytes(src.read())
        with zipfile.ZipFile(archive) as package:
            print(name, package.namelist(), file=sys.stderr)
            assert package.testzip() is None
