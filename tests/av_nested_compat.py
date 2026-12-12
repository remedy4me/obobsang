"""Persist and replay four independent recursive views with a disposable SiYuan kernel."""
import argparse
from copy import deepcopy
import json
import os
from pathlib import Path
import subprocess
import sys
import tempfile
import time

sys.dont_write_bytecode = True
from av_group_compat import (
    ROOT, AV, AVFILE, BOX, DOC, TABLE, GALLERY, TB, GB, api, kernel_api, post, FIRST, SECOND
)
from av_option_links import copy_pair, stage
from av_option_compat import raw, compare
from av_visual_compat import initial, settings, BOARD, MONTH, cards, dates
from av_filter_compat import combine, leaf, visible
from av_date_compat import fixed, relative

BLOCKS = dict(table=TB,gallery=GB,kanban="20261212091000-boards1",calendar="20261212091000-month01")
VIEWS = dict(table=TABLE,gallery=GALLERY,kanban=BOARD,calendar=MONTH)


def rust(tmp,*extra):
    return json.loads(subprocess.check_output([
        "cargo","run","--offline","--locked","--no-default-features","--example",
        "av_nested_interop","--",tmp,*extra],cwd=ROOT))


def mirrors(data):
    note = data / BOX / f"{DOC}.sy"
    tree = json.loads(note.read_bytes())
    tree["Children"] = [dict(
        ID=block, Type="NodeAttributeView", AttributeViewID=AV, AttributeViewType=layout,
        Properties={"id":block,"updated":block[:14],"custom-sy-av-view":VIEWS[layout]})
        for layout, block in BLOCKS.items()]
    note.write_text(json.dumps(tree,ensure_ascii=False),encoding="utf-8")


def filters(phase):
    title = leaf("block","Contains","三体")
    pending = leaf("select","=",["待审核"])
    pending["value"]["mSelect"][0]["color"] = "3"
    award = leaf("mSelect","Contains",["获奖"])
    award["value"]["mSelect"][0]["color"] = "4"
    missing = fixed("Is empty")
    end = fixed("Is between","2026-03-07","2026-03-08",endpoint="end")
    moving = relative(3,-1,1,"end")
    # Group depth 0..3. Exchange sibling order and change the root logic.
    left = combine("or",award,combine("and",title,combine("or",moving,end)))
    right = combine("and",pending,end)
    initial = [combine("and",left,right)]
    edited = [combine("or",right,left,missing)]
    reorder = [combine("or",missing,left,right)]
    implicit = [combine("or",award,missing),combine("or",title,end)]
    choices = [initial,edited,reorder,implicit]
    return {kind:deepcopy(choices[(i+phase)%len(choices)]) for i,kind in enumerate(VIEWS)}


def set_all(base, expressions):
    for kind, block in BLOCKS.items():
        api(base,"av/setAttrViewFilters",avID=AV,blockID=block,data=expressions[kind])


def state(base,data):
    rules={v["type"]:v["filters"] for v in raw(data)["views"]}
    rows=visible(base)
    groups=cards(base,BOARD)
    rows["kanban"]=sorted({row for _,items in groups for row in items})
    # The calendar API additionally omits undated rows outside the requested range.
    return dict(rules=rules,rows=rows,groups=groups,calendar=dates(base,MONTH))


def check(native,local):
    for kind in VIEWS:
        compare(kind,native["rules"][kind],local[kind]["rules"])
        rows=local[kind]["rows"]
        if kind=="calendar":
            dated={item for day in native["calendar"] for item in day}
            assert dated == set(rows) & {FIRST, SECOND}, (dated,rows)
        else:
            compare(kind+" rows",native["rows"][kind],sorted(rows) if kind=="kanban" else rows)


def run(tmp,app,kernel):
    init=tmp/"init"
    data=init/"workspace/data"
    stage(data,app)
    with kernel_api(init,app,kernel) as base:
        initial(base,data)
        settings(base)
        data2=tmp/"native/workspace/data"
        copy_pair(data,data2,False)
        mirrors(data2)
    with kernel_api(tmp/"native",app,kernel) as base:
        data=data2
        set_all(base,filters(0))
        before=state(base,data)
        invalid=combine("and",filters(0)["table"][0])
        attempt=post(base,"av/setAttrViewFilters",dict(avID=AV,blockID=TB,data=[invalid]))
        assert attempt["code"] != 0, attempt
        compare("depth guard",before,state(base,data))
        copy_pair(data,tmp/"source",False)
        request=filters(1)
        (tmp/"input.json").write_text(json.dumps(request),encoding="utf-8")
        set_all(base,request)
        after=state(base,data)
        version=api(base,"system/getWorkspaceInfo")["siyuanVer"]
    local=rust(tmp)
    check(before,local["before"])
    check(after,local["after"])
    assert (tmp/"snapshot"/AVFILE).read_bytes()==(tmp/"source"/AVFILE).read_bytes()
    expected=raw(tmp/"source")
    for v in expected["views"]:
        v["filters"]=after["rules"][v["type"]]
    compare("only filters changed",expected,raw(tmp/"export"))
    reopen=tmp/"reopen"
    data=reopen/"workspace/data"
    copy_pair(tmp/"export",data,False)
    with kernel_api(reopen,app,kernel) as base:
        compare("kernel reopen",after,state(base,data))
        set_all(base,filters(2))
        final=state(base,data)
        copy_pair(data,reopen/"source",False)
        check(final,rust(reopen,"read"))
    return dict(version=version,views=list(VIEWS),before=before["rows"],after=after,
                reimport=final["rows"],calendar_reimport=final["calendar"])


if __name__=="__main__":
    parser=argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--app",type=Path,default=ROOT.parent/"siyuanVIP/app")
    parser.add_argument("--kernel",type=Path,default=ROOT.parent/".siyuan-dev/SiYuan-Kernel")
    parser.add_argument("--report",type=Path)
    args=parser.parse_args()
    os.environ["TZ"]="America/New_York"
    time.tzset()
    with tempfile.TemporaryDirectory() as tmp:
        report=run(Path(tmp),args.app.resolve(),args.kernel.resolve())
    if args.report:
        with args.report.open("x",encoding="utf-8") as stream:
            json.dump(report,stream,ensure_ascii=False,indent=2)
            stream.write("\n")
    print("Native filters verified through four group levels in all four layouts.")
