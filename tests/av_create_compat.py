"""Create a native AV, insert it and a fresh AV from Rust, then edit them in SiYuan."""
import argparse
import json
from pathlib import Path
import shutil
import subprocess
import sys
import tempfile

sys.dont_write_bytecode = True
from av_group_compat import AV, AVFILE, BOX, DOC, TB, ROOT, kernel_api, api

NOTE = Path(BOX) / f"{DOC}.sy"


def rust(root, *args):
    return json.loads(subprocess.check_output([
        "cargo", "run", "--offline", "--locked", "--no-default-features", "--example",
        "av_create_interop", "--", root, *args], cwd=ROOT))


def write(path, data):
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_text(json.dumps(data, ensure_ascii=False), encoding="utf-8")


def read(path):
    return json.loads(path.read_bytes())


def seed(data):
    write(data / BOX / ".siyuan/conf.json", {"name": "测试", "closed": False})
    write(data / NOTE, {"ID": DOC, "Type": "NodeDocument", "Spec": "2",
        "Properties": {"id": DOC, "updated": DOC[:14], "type": "doc", "title": "数据库"},
        "Children": [{"ID": TB, "Type": "NodeAttributeView", "AttributeViewID": AV,
                      "AttributeViewType": "table", "Properties": {"id": TB, "updated": TB[:14]}}]})


def copy(source, dest, extra=None):
    for name in [NOTE, Path(BOX) / ".siyuan/conf.json", AVFILE] + ([extra] if extra else []):
        (dest / name).parent.mkdir(parents=True, exist_ok=True)
        shutil.copyfile(source / name, dest / name)


def compare_default(reference, new):
    # Only the native generator's IDs and localized labels are nondeterministic.
    reference["name"] = "任务"
    reference["id"] = new["id"]
    a, b = reference["views"][0], new["views"][0]
    a["name"] = "表格"
    a["id"] = b["id"]
    a["table"]["id"] = b["table"]["id"]
    for i, name in enumerate(["事项", "状态"]):
        key = reference["keyValues"][i]["key"]
        key["name"] = name
        key["id"] = new["keyValues"][i]["key"]["id"]
        a["table"]["columns"][i]["id"] = key["id"]
    assert new == reference, (new, reference)


def render(base, key, block, create=False):
    return api(base, "av/renderAttributeView", id=key, blockID=block,
               createIfNotExist=create, deferHTTPTemplates=True)


def run(tmp, app, kernel):
    native = tmp / "native"
    data = native / "workspace/data"
    seed(data)
    with kernel_api(native, app, kernel) as base:
        render(base, AV, TB, True)
        version = api(base, "system/getWorkspaceInfo")["siyuanVer"]
        copy(data, tmp / "source")
    info = rust(tmp)
    extra = Path("storage/av") / (info["id"] + ".json")
    for name in [NOTE, AVFILE, Path(BOX) / ".siyuan/conf.json"]:
        assert (tmp / "snapshot" / name).read_bytes() == (tmp / "source" / name).read_bytes()
    assert not (tmp / "snapshot" / extra).exists()
    assert (tmp / "current" / AVFILE).read_bytes() == (tmp / "source" / AVFILE).read_bytes()
    compare_default(read(tmp / "source" / AVFILE), read(tmp / "blank" / extra))
    reopened = tmp / "reopen"
    data = reopened / "workspace/data"
    copy(tmp / "current", data, extra)
    with kernel_api(reopened, app, kernel) as base:
        mirror = render(base, AV, info["mirror"]["block"])
        assert mirror["view"]["id"] == info["mirror"]["view"]
        for which in ("new", "again"):
            result = render(base, info["id"], info[which]["block"])
            assert result["name"] == "项目清单"
            view = result["view"]
            assert view["id"] == info[which]["view"], (which, view["id"], info)
            assert [row["id"] for row in view["rows"]] == [info["row"]]
            assert view["rows"][0]["cells"][0]["value"]["block"]["content"] == "联测"
        item = api(base, "av/createAttributeViewItem", avID=info["id"],
                   blockID=info["new"]["block"], viewID=info["new"]["view"])
        assert item["isDetached"], item
        primary = read(data / extra)["keyValues"][0]["key"]["id"]
        api(base, "av/setAttributeViewBlockAttr", avID=info["id"], keyID=primary, itemID=item["itemID"],
            value={"type": "block", "isDetached": True, "block": {"content": "原版新增"}})
        api(base, "sqlite/flushTransaction")
        updated = render(base, info["id"], info["again"]["block"])
        assert len(updated["view"]["rows"]) == 2
        copy(data, reopened / "source", extra)
        reread = rust(reopened, info["id"])
        assert reread["name"] == "项目清单"
        assert reread["views"] == [info["new"]["view"], info["again"]["view"]]
        assert dict(reread["rows"]) == {info["row"]: "联测", item["itemID"]: "原版新增"}, reread
    return dict(version=version, spec=read(tmp / "blank" / extra)["spec"], native_defaults=True,
                snapshot_unchanged=True, native_mirror=True, reread=reread)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--app", type=Path, default=ROOT.parent / "siyuanVIP/app")
    parser.add_argument("--kernel", type=Path, default=ROOT.parent / ".siyuan-dev/SiYuan-Kernel")
    parser.add_argument("--report", type=Path)
    args = parser.parse_args()
    with tempfile.TemporaryDirectory() as tmp:
        report = run(Path(tmp), args.app.resolve(), args.kernel.resolve())
        if args.report:
            with args.report.open("x", encoding="utf-8") as out:
                json.dump(report, out, ensure_ascii=False, indent=2)
                out.write("\n")
        print(json.dumps(report,ensure_ascii=False))
