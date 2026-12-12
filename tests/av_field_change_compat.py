"""Exercise merge vs merge+remove, dependency guards and native column deletion."""
import argparse
import json
from pathlib import Path
import subprocess
import sys
import tempfile

sys.dont_write_bytecode = True
from av_group_compat import (
    ROOT, AV, AVFILE, GENRE, STATUS, FIRST, TB, TABLE, GB, GALLERY,
    api, kernel_api, group, projection,
)
from av_option_links import (
    AUTHOR_FILE, INDEX, stage, copy_pair, readings, conditions,
    author_data, setup as link_setup,
)
from av_filter_compat import combine
from av_option_compat import raw, field_data, stored, transaction, setup, compare, op

DROP = "20261212080000-column1"
EMPTY = "20261212080000-column2"
CHOICE = "20261212080000-column3"


def rust(root, *extra):
    return json.loads(subprocess.check_output([
        "cargo", "run", "--offline", "--locked", "--no-default-features",
        "--example", "av_field_change_interop", "--", root, *extra], cwd=ROOT))


def seed(data, app):
    stage(data, app)
    doc = raw(data)
    genre = field_data(doc, GENRE)
    next(v for v in genre["values"] if v["blockID"] == FIRST)["mSelect"].append(
        dict(content="改编", color="8"))
    for field, target in [(GENRE, "改编"), (STATUS, "已完成")]:
        key = field_data(doc, field)["key"]
        next(o for o in key["options"] if o["name"] == target)["desc"] = "保留目标说明"
    doc["keyValues"].append(dict(
        key=dict(id=DROP, name="临时字段", type="text"),
        values=[dict(id="20261212080000-value01", type="text", keyID=DROP, blockID=FIRST,
                     text=dict(content="随字段删除"))]))
    doc["keyValues"].extend([
        dict(key=dict(id=EMPTY,name="空字段",type="text"),values=[]),
        dict(key=dict(id=CHOICE,name="选项",type="mSelect",options=[dict(name="有效",color="3")]),
             values=[dict(id="20261212080000-value02",type="mSelect",keyID=CHOICE,blockID=FIRST,
                          mSelect=[dict(content="有效",color="3")])])])
    for view in doc["views"]:
        for field in [DROP,EMPTY,CHOICE]:
            view[view["type"]]["columns" if view["type"] == "table" else "fields"].append(
                dict(id=field, hidden=view["type"] != "table"))
    (data / AVFILE).write_text(json.dumps(doc, ensure_ascii=False), encoding="utf-8")


def merge(base, data, field, old, new, remove=False):
    block, view = (TB,TABLE) if field == STATUS else (GB,GALLERY)
    def replace(a,b):
        return op("updateAttrViewColOption", dict(oldName=a,newName=b,newDesc="无效",newColor="2"),
                  field, block, view)
    transaction(base, [(replace(old,new), replace(new,old))])
    options = field_data(raw(data),field)["key"]["options"]
    assert any(o["name"] == old for o in options), options
    assert next(o for o in options if o["name"] == new)["desc"] == "保留目标说明"
    if remove:
        transaction(base, [(op("removeAttrViewColOption", old, field, block, view),
                            op("updateAttrViewColOptions", options, field, block, view))])


def state(data):
    doc = raw(data)
    return dict(fields=doc["keyValues"], ids=doc.get("keyIDs"), views=[
        [v.get(k) for k in ("table","gallery","sorts","filters","conditionalColors")]
        for v in doc["views"]], saved=stored(doc), related=conditions(author_data(data)))


def run(tmp,app,kernel):
    native = tmp / "native"
    data = native / "workspace/data"
    seed(data,app)
    with kernel_api(native,app,kernel) as base:
        link_setup(base)
        group(base,TB,STATUS,False)
        group(base,GB,GENRE,True)
        setup(base)
        doc = raw(data)
        templates = doc["newItemTemplates"]
        templates[0]["fieldValues"][DROP] = dict(mode="static",value=dict(type="text",text=dict(content="旧默认值")))
        config = dict(defaultTemplateID=doc["defaultTemplateID"],templates=templates)
        transaction(base, [(op("setAttrViewNewItemTemplates",config,AV),
                            op("setAttrViewNewItemTemplates",dict(templates=[]),AV))])
        api(base,"av/setAttrViewSorts",avID=AV,blockID=TB,data=[dict(column=DROP,order="ASC")])
        rule = dict(column=DROP,operator="Contains",value=dict(type="text",text=dict(content="删除")))
        expr = combine("and",*doc["views"][0]["filters"],combine("or",rule))
        api(base,"av/setAttrViewFilters",avID=AV,blockID=TB,data=[expr])
        projection(base)
        copy_pair(data,tmp / "source",True)
        result = rust(tmp)
        for path in [AVFILE,AUTHOR_FILE,INDEX]:
            assert (tmp/"source"/path).read_bytes() == (tmp/"snapshot"/path).read_bytes()
        rendered = {}
        for step in ["single","multi","delete","empty","narrow","widen"]:
            if step == "single":
                merge(base,data,STATUS,"待审核","已完成")
            elif step == "multi":
                merge(base,data,GENRE,"获奖","改编",True)
            elif step == "delete":
                transaction(base,[(op("removeAttrViewCol",None,DROP),op("addAttrViewCol",None,DROP))])
            else:
                field = EMPTY if step == "empty" else CHOICE
                before = field_data(raw(data),field)["key"]
                target = dict(empty="number",narrow="select",widen="mSelect")[step]
                action = dict(action="updateAttrViewCol",id=field,avID=AV,blockID=TB,viewID=TABLE,
                              name=before["name"],type=target)
                transaction(base,[(action,dict(action,type=before["type"]))])
            compare(step,state(data),state(tmp/step))
            rendered[step] = dict(groups=projection(base), peers=readings(base,data))
            assert (tmp/step/INDEX).read_bytes() == (tmp/"source"/INDEX).read_bytes()
        version = api(base, "system/getWorkspaceInfo")["siyuanVer"]
    for step in rendered:
        folder = tmp / f"open-{step}"
        data = folder / "workspace/data"
        copy_pair(tmp/step,data,True)
        with kernel_api(folder,app,kernel) as base:
            compare(step, rendered[step], dict(groups=projection(base), peers=readings(base,data)))
            if step in ["empty","narrow","widen"]:
                compare("reopen-"+step,state(tmp/step),state(data))
            if step == "widen":
                assert DROP not in json.dumps(raw(data))
                merge(base,data,GENRE,"科幻","改编",True)
                copy_pair(data,folder/"source",True)
                reread = rust(folder,"read")
                assert DROP not in [k["id"] for k in reread["fields"]]
                field = next(o for o in reread["options"] if o["id"] == GENRE)
                assert [o["name"] for o in field["options"]] == ["改编"]
    return dict(version=version, results=result, rendered=rendered, reread=reread)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--app", type=Path, default=ROOT.parent / "siyuanVIP/app")
    parser.add_argument("--kernel", type=Path, default=ROOT.parent / ".siyuan-dev/SiYuan-Kernel")
    parser.add_argument("--report", type=Path)
    args = parser.parse_args()
    with tempfile.TemporaryDirectory() as tmp:
        report = run(Path(tmp),args.app.resolve(),args.kernel.resolve())
    if args.report:
        with args.report.open("x",encoding="utf-8") as output:
            json.dump(report,output,ensure_ascii=False,indent=2)
            output.write("\n")
    print("Verified native single/multi choice merge, field removal, reimport and editing.")
