"""Run an isolated, bidirectional SiYuan notebook encryption test. Linux, no existing profile."""

import argparse
from contextlib import contextmanager
import hashlib
import json
from pathlib import Path
import secrets
import shutil
import subprocess
import sys
import tempfile
import urllib.request
import zipfile

sys.dont_write_bytecode = True
from api_native import ROOT, kernel_api, post
from notebook_compat import files, ready

KEY = Path(".siyuan/data-crypto-backup.json")
CONF = Path(".siyuan/conf.json")
ICON = "1f4da"
NAME = "原生加密测试"
TEXT = "仅供合成测试的正文"
ROW = "临时加密行"
HTTP = urllib.request.build_opener(urllib.request.ProxyHandler({}))


def api(base, route, **body):
    result = post(base, route, body)
    if result["code"]:
        raise AssertionError((route, result["code"]))
    return result["data"]


def upload(base, route, path, password):
    boundary = secrets.token_hex(20)
    message = (f'--{boundary}\r\nContent-Disposition: form-data; name="password"\r\n\r\n'
               f'{password}\r\n--{boundary}\r\nContent-Disposition: form-data; name="file"; '
               f'filename="{path.name}"\r\nContent-Type: application/octet-stream\r\n\r\n').encode()
    request = urllib.request.Request(base + "notebook/" + route,
                                     message + path.read_bytes() + f"\r\n--{boundary}--\r\n".encode(),
                                     {"Content-Type": f"multipart/form-data; boundary={boundary}"})
    with HTTP.open(request, timeout=30) as response:
        result = json.load(response)
        if result["code"]:
            raise AssertionError((route, result["code"]))


@contextmanager
def kernel(args, data=None):
    with tempfile.TemporaryDirectory() as tmp:
        folder = Path(tmp)
        target = folder / "workspace/data"
        if data:
            shutil.copytree(data, target)
        else:
            target.mkdir(parents=True)
        with kernel_api(folder, args.app, args.kernel) as base:
            yield base, target


def state(base, fixture):
    box, parent, child, link, block, av = fixture
    conf = ready(base, box)
    assert conf["name"] == NAME and conf["icon"] == ICON
    result = {}
    for doc, title, path in [(parent, "书架", f"/{parent}.sy"), (child, "手记", f"/{parent}/{child}.sy")]:
        info = api(base, "block/getBlockInfo", id=doc)
        assert info["rootTitle"] == title and info["path"] == path and info["box"] == box
        result[doc] = api(base, "block/getBlockKramdown", id=doc)["kramdown"]
    assert TEXT in result[parent] and link in result[child] and av in result[child]
    rendered = api(base, "av/renderAttributeView", id=av, blockID=block, createIfNotExist=False)
    row, = rendered["view"]["rows"]
    primary = row["cells"][0]["value"]
    assert primary["block"]["content"] == ROW
    result["database"] = (rendered["viewID"], row["id"], primary["id"], primary["block"]["content"])
    assert link.startswith("assets/") and link.endswith("?box=" + box)
    with HTTP.open(base.removesuffix("api/") + link, timeout=15) as response:
        result["asset"] = hashlib.sha256(response.read()).hexdigest()
    return result


def export_key(base, data, path):
    file = api(base, "notebook/exportNotebookCryptoBackup")["file"]
    exported = data.parent / "temp/export" / Path(file).name
    assert exported.read_bytes() == (data / KEY).read_bytes()
    shutil.copyfile(exported, path)


def create(args, root, old, password):
    with kernel(args) as (base, data):
        api(base, "notebook/enableEncryptedNotebooks", password=old)
        box = api(base, "notebook/createEncryptedNotebook", name=NAME, password=old)["notebook"]["id"]
        ready(base, box)
        parent = api(base, "filetree/createDocWithMd", notebook=box, path="/书架", markdown="**" + TEXT + "**")
        attachment = root / "sample.bin"
        attachment.write_bytes(secrets.token_bytes((1 << 20) + 13))
        item = api(base, "asset/insertLocalAssets", id=parent, assetPaths=[str(attachment)])
        link = item["succFiles"][0]["path"]
        child = api(base, "filetree/createDocWithMd", notebook=box, path="/书架/手记", markdown=f"[附件]({link})")
        api(base, "notebook/setNotebookIcon", notebook=box, icon=ICON)
        api(base, "sqlite/flushTransaction")
        # Use the original DOM insertion and rendering API to create an AV file
        # and its encrypted mirror index in the same notebook.
        block = "20261210080000-" + secrets.token_hex(4)[:7]
        av = "20261210080001-" + secrets.token_hex(4)[:7]
        dom = (f'<div class="av" data-node-id="{block}" data-av-id="{av}" '
               'data-type="NodeAttributeView" data-av-type="table"></div>')
        api(base, "block/appendBlock", dataType="dom", data=dom, parentID=child)
        api(base, "sqlite/flushTransaction")
        view = api(base, "av/renderAttributeView", id=av, blockID=block, createIfNotExist=True)["view"]
        value = dict(keyID=view["columns"][0]["id"], type="block", block={"content": ROW}, isDetached=True)
        api(base, "av/appendAttributeViewDetachedBlocksWithValues", avID=av, blocksValues=[[value]])
        api(base, "sqlite/flushTransaction")
        fixture = box, parent, child, link, block, av
        reference = state(base, fixture)
        assert reference["asset"] == hashlib.sha256(attachment.read_bytes()).hexdigest()
        api(base, "notebook/lockNotebook", notebook=box)
        shutil.copytree(data / box, root / "old" / box)
        api(base, "notebook/changeMasterPassword", oldPassword=old, newPassword=password)
        export_key(base, data, root / "native.json")
        shutil.copytree(data / box, root / "native" / box)
        # Archive preparation copies the ciphertext. Never commit the removal.
        action = api(base, "notebook/prepareNotebookArchive", notebooks=[box])
        archive = data.parent / "temp/export" / Path(action["file"]).name
        verify_archive(archive, box)
        return fixture, reference


def verify_archive(archive, box):
    with zipfile.ZipFile(archive) as z:
        doc = json.loads(z.read("manifest.json"))
        assert doc["format"] == "siyuan-encrypted-notebooks" and doc["version"] == 1
        assert doc["notebooks"] == [box]
        assert "keys/backup.json" in doc["files"]
        for name, item in doc["files"].items():
            payload = z.read(name)
            assert len(payload) == item["size"] and hashlib.sha256(payload).hexdigest() == item["sha256"]
        return len(doc["files"])


def cli(args, command, source, target, password, *extra, reject=False):
    result = subprocess.run([args.cli, "notebook-" + command, source, target, *extra],
                            input=password + "\n", capture_output=True, text=True, timeout=60)
    assert password not in result.stdout + result.stderr
    if reject:
        assert result.returncode and not target.exists()
        return None
    if result.returncode:
        raise AssertionError((command, result.stderr))
    report = json.loads(result.stdout)
    assert (report["documents"], report["assets"]) == (2, 1)
    assert report["av_files"] == 2
    assert report["encrypted"] == (command == "encrypt") and report["authenticated_inventory"] is False
    return report


def unlock(base, fixture, password, reference):
    api(base, "notebook/unlockAndOpenNotebook", notebook=fixture[0], password=password)
    assert state(base, fixture) == reference


def run(args, root):
    old, master, fresh = [secrets.token_urlsafe(32) for _ in range(3)]
    fixture, reference = create(args, root, old, master)
    box, parent, child, link, block, av = fixture
    native, clear, locked = root / "native" / box, root / "clear", root / "locked"
    saved = files(native)
    backup = root / "native.json"
    report = {"decrypted": cli(args, "decrypt", native, clear, master, backup)}
    assert files(native) == saved
    assert not (clear / KEY).exists() and not (clear / box / ".siyuan/notebook-crypto-backup.json").exists()
    plain = json.loads((clear / box / CONF).read_bytes())
    assert not plain["encrypted"] and plain["boxCrypt"] is None
    assert (clear / box / link.split("?")[0]).read_bytes() == (root / "sample.bin").read_bytes()
    historical = root / "previous"
    cli(args, "decrypt", root / "old" / box, historical, master, backup)
    assert files(historical) == files(clear)
    print("Go key rotation and export → Rust current and historical envelopes verified", flush=True)
    cli(args, "decrypt", native, root / "wrong", secrets.token_urlsafe(32), backup, reject=True)
    altered = root / "modified" / box
    shutil.copytree(native, altered)
    for path in (altered / parent / f"{child}.sy", altered / link.split("?")[0],
                 altered / "storage/av/blocks.msgpack", altered / f"storage/av/{av}.json"):
        original = path.read_bytes()
        data = bytearray(original)
        data[-8] ^= 1
        path.write_bytes(data)
        cli(args, "decrypt", altered, root / "rejected", master, backup, reject=True)
        path.write_bytes(original)
    with kernel(args, clear) as (base, _):
        assert state(base, fixture) == reference
    report["encrypted"] = cli(args, "encrypt", clear, locked, fresh)
    assert (locked / KEY).read_bytes() != backup.read_bytes()
    assert (locked / box / f"{parent}.sy").read_bytes()[:7] == b"SENC\x01\x01\x0c"
    assert (locked / box / link.split("?")[0]).read_bytes()[:4] == b"SYAE"
    for raw in files(locked).values():
        assert all(value.encode() not in raw for value in (fresh, TEXT, ROW))
    with kernel(args, locked) as (base, data):
        unlock(base, fixture, fresh, reference)
        api(base, "notebook/lockNotebook", notebook=box)
        action = api(base, "notebook/prepareNotebookArchive", notebooks=[box])
        archive = root / "roundtrip.zip"
        shutil.copyfile(data.parent / "temp/export" / Path(action["file"]).name, archive)
        report["archive_files"] = verify_archive(archive, box)
    print("Go verified both Rust copies, including both document paths, metadata, database row and asset bytes", flush=True)
    # Check both official recovery paths in fresh, independent workspaces.
    keyless = root / "keyless"
    shutil.copytree(locked / box, keyless / box)
    with kernel(args, keyless) as (base, _):
        upload(base, "importNotebookCryptoBackup", locked / KEY, fresh)
        unlock(base, fixture, fresh, reference)
    with kernel(args) as (base, _):
        upload(base, "importNotebookArchive", archive, fresh)
        unlock(base, fixture, fresh, reference)
    assert files(native) == saved
    report.update(asset_size=(root / "sample.bin").stat().st_size, asset_sha256=reference["asset"],
                  history_kek_verified=True, rejected=["wrong password", "modified document", "modified attachment",
                  "modified mirror index", "modified AV definition"],
                  native_recovery=["importNotebookCryptoBackup", "importNotebookArchive"])
    return report


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("cli", type=Path, help="obobsang-cli built with --no-default-features")
    parser.add_argument("--app", type=Path, default=ROOT.parent / "siyuanVIP/app")
    parser.add_argument("--kernel", type=Path, default=ROOT.parent / ".siyuan-dev/SiYuan-Kernel")
    parser.add_argument("--report", type=Path, help="write a new JSON receipt without secrets")
    args = parser.parse_args()
    args.app, args.kernel = args.app.resolve(), args.kernel.resolve()
    with tempfile.TemporaryDirectory() as tmp:
        root = Path(tmp)
        args.cli = shutil.copy(args.cli, root / "obobsang-cli")
        result = run(args, root)
        if args.report:
            with args.report.open("x", encoding="utf-8") as out:
                json.dump(result, out, ensure_ascii=False, indent=2)
                out.write("\n")
    print("Go recovered the Rust notebook via both native key import and native archive import")


if __name__ == "__main__":
    main()
