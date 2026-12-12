"""Read-only SQL differential. Native tests use SELECT on a disposable fixture only."""
import json
import os
from pathlib import Path
import re
import subprocess
import tempfile

from dom_tokens import DOM
from api_native import (BOX, CHILD, CP, DOC, H1, H2, H3, HIDDEN, LIST, ITEM, MISSING,
                        P1, P2, ROOT, SIBLING, differences, kernel_api,
                        post, query, rust_api, seed)

ROUTE = "query/sql"
STATEMENTS = [
    "SELECT * FROM blocks ORDER BY id",
    "SELECT * FROM refs ORDER BY block_id",
    "SELECT * FROM spans ORDER BY block_id",
    "SELECT * FROM attributes ORDER BY block_id, name",
    "select id, parent_id, root_id, hash, sort, created, updated from blocks order by id",
    "select id, type, length, subtype, content, fcontent, markdown from blocks order by id",
    "select id, alias, name, tag, memo, box, path, hpath from blocks order by id",
    "select id, name, alias from blocks where alias != '' or name != '' order by id",
    "select id from blocks where memo <> '' order by id",
    "select id from blocks where subtype='h1' order by id",
    f"select id from blocks where root_id='{DOC}' and type='p' order by id",
    f"select id, content from blocks where id='{P2}'",
    f"select id from blocks where box='{BOX}' and type='d' order by hpath",
    f"select count(*) as n from blocks where parent_id='{DOC}'",
    "select id from blocks where content like '%段落%' order by id",
    "select id from blocks where content not like '%A%' order by id",
    "select id from blocks where markdown like '%((%' order by id",
    "select id from blocks where ial like '%bookmark=%' order by id",
    "select id from blocks where hpath like '/父文档/%' order by id",
    "select id from blocks where type in ('d','h') order by id",
    "select id from blocks where (type='h' or type='p') and length>2 order by id",
    "select id from blocks where updated between '20261027110100' and '20261027110200' order by id",
    "select id from blocks where updated is null order by id",
    "select id from blocks where 0",
    "select count(*) from blocks",
    "select count(distinct root_id) as documents from blocks",
    "select sum(length) as chars, max(updated) as latest, min(id) as first from blocks",
    "select distinct type from blocks order by type",
    "select type, count(*) as n from blocks group by type order by type",
    "select root_id, count(*) as n from blocks group by root_id having count(*)>1 order by root_id",
    "select type, subtype, count(*) as n from blocks group by type, subtype order by type, subtype",
    "select substr(created,1,8) as day, length(content) as chars from blocks order by id",
    "select id, coalesce(nullif(name,''),content) as label from blocks order by id",
    "select id from blocks where instr(content,'First')>0 order by id",
    "select id from blocks where id in (select def_block_id from refs)",
    "select id from blocks where id not in (select block_id from refs) order by id",
    "select id from blocks where id in (select block_id from attributes where name='bookmark') order by id",
    "select b.id from blocks b where exists (select 1 from refs r where r.block_id=b.id)",
    "select r.content, b.id from refs r join blocks b on b.id=r.def_block_id",
    "select b.content,r.def_block_id from refs as r inner join blocks as b on r.block_id=b.id",
    "select a.value,b.content from attributes a left join blocks b on b.id=a.block_id where a.name='bookmark' order by b.id",
    "select b.* from refs r join blocks b on b.id=r.def_block_id",
    "select id AS ID, type AS TYPE from blocks order by id limit 0",
    "select id from blocks order by updated desc,id limit 3 offset 2",
    "select id from blocks order by id limit 3,4",
    "select 1 as a, 2.5 as b, null as c, '' as d",
    "select 1 as n, 2 as n",
    "select 'it''s;ok' as label",
    "select 'limit 10' as note;",
    "/* limit 4 */ select id from blocks order by id; -- limit 1",
    "select id from blocks where id in (select id from blocks limit 0)",
    "select * from missing_table",
]
BASE = [(ROUTE, {"stmt": sql, "mode": mode}) for sql in STATEMENTS for mode in ("", "readonly")]
BASE += [(ROUTE, body) for body in [
    {}, {"stmt": None}, {"stmt": False}, {"stmt": 12}, {"stmt": ""}, {"stmt": "  "},
    {"stmt": "select 1", "mode": None}, {"stmt": "select 1", "mode": 1},
    {"stmt": "select 1", "mode": "unknown"}, {"stmt": "select 1; select 2"},
    {"stmt": "select missing_column from blocks", "mode": "readonly"},
    {"stmt": "select id from blocks order by id limit 2"},
]]
LARGE = [(ROUTE, {"stmt": "select id from blocks order by id" + suffix})
         for suffix in ("", " limit 64", " limit 65", " limit 256", " limit 10 offset 64",
                        " limit 200,10", " /*limit 1*/")]
LARGE += [(ROUTE, {"stmt": f"select id from blocks where root_id='{SIBLING}' order by id"})]
GET = "search/getEmbedBlock"
SEARCH = "search/searchEmbedBlock"


def embeds():
    for crumb in (False, True):
        for key in (DOC, P1, P2, H1, H2, H3, CHILD, CP, SIBLING, HIDDEN, LIST, ITEM):
            for mode in ((0, 1, 2) if key in (H1, H2) else (0,)):
                opts = dict(embedBlockID=P1, headingMode=mode, breadcrumb=crumb)
                yield GET, dict(opts, includeIDs=[key])
                yield SEARCH, dict(opts, stmt=f"select * from blocks where id='{key}'", excludeIDs=[])
    for keys in ([], ["bad", MISSING], [H1, CP, H3, P1, P1, H3], [SIBLING, CHILD, DOC]):
        yield GET, dict(embedBlockID="", includeIDs=keys, notebook=BOX)
    for stmt in ("select * from blocks where type='p' order by id",
                 "select * from blocks where type='d' order by id",
                 "select * from blocks where id in (select def_block_id from refs)",
                 "select * from blocks where 0", "select id from blocks", "select 1",
                 "select * from blocks limit 0", "select * from unknown_table",
                 "select * from blocks; select 1"):
        yield SEARCH, dict(embedBlockID=P2, stmt=stmt, excludeIDs=[None, H2, P1], breadcrumb=True)
    for path in (GET, SEARCH):
        for body in ({}, dict(embedBlockID=1), dict(embedBlockID=""),
                     dict(embedBlockID="", headingMode="bad"), dict(embedBlockID=P1, breadcrumb="bad")):
            yield path, body
    for keys in (None, ["x", 123]):
        yield GET, dict(embedBlockID="", includeIDs=keys)
        yield SEARCH, dict(embedBlockID="", stmt="select * from blocks", excludeIDs=keys)
    yield SEARCH, dict(embedBlockID=P1, stmt="select * from blocks")
    yield SEARCH, dict(embedBlockID=P1, stmt=None, excludeIDs=[])
    yield GET, dict(embedBlockID=P1, includeIDs=[CP], headingMode=2.9, breadcrumb=None, notebook=123)


EMBEDS = list(embeds())
CASES = BASE + LARGE + EMBEDS


def canonical(path, body, response):
    """Validate generated index IDs and compare IAL as unordered attribute maps."""
    if response["code"]:
        return
    if path != ROUTE:
        for item in response["data"]["blocks"]:
            block = item["block"]
            block["content"] = DOM(block["content"]).parts
        return
    generated = body["stmt"].lower().startswith(("select * from refs", "select * from attributes",
                                                "select * from spans"))
    ids = set()
    for row in response["data"]:
        if generated:
            key = row.pop("id")
            assert re.fullmatch("[0-9]{14}-[0-9a-z]{7}", key) and key not in ids
            ids.add(key)
        ial = row.get("ial")
        if ial:
            attrs = re.findall(r' ([^ =]+)="([^"]*)"', ial)
            assert "{:" + "".join(f' {k}="{v}"' for k, v in attrs) + "}" == ial
            row["ial"] = sorted(attrs)


def run(folder, large):
    data, db = folder / "workspace/data", folder / "db"
    seed(data)
    if large:
        file = data / BOX / f"{SIBLING}.sy"
        doc = json.loads(file.read_bytes())
        for n in range(62):
            key = f"2026102812{n // 60:02d}{n % 60:02d}-sql{n:04d}"
            doc["Children"].append(dict(ID=key, Type="NodeParagraph",
                                        Properties=dict(id=key, updated=key[:14]),
                                        Children=[dict(Type="NodeText", Data=f"Line {n}")]))
        file.write_text(json.dumps(doc, ensure_ascii=False))
    bins = Path(os.environ.get("CARGO_TARGET_DIR", ROOT / "target")) / "debug"
    cli = bins / "obobsang-cli"
    subprocess.run([bins / "examples/api_fixture", data, db], check=True)
    errors = []
    with kernel_api(folder, ROOT.parent / "siyuanVIP/app", ROOT.parent / ".siyuan-dev/SiYuan-Kernel") as go, \
            rust_api(cli, db) as http:
        for path, body in (LARGE if large else BASE + EMBEDS):
            native = post(go, path, body)
            if large and body == LARGE[0][1]:
                assert native["truncated"] and len(native["data"]) == native["limit"] == 64
            if large and body == LARGE[-1][1]:
                assert not native["truncated"] and len(native["data"]) == 64
            canonical(path, body, native)
            for label, resp in (("CLI", query(cli, db, path, body)), ("HTTP", http(path, body))):
                canonical(path, body, resp)
                if native != resp:
                    errors.append((label, body, list(differences(native, resp))[:3]))
        if not large:
            # Negative tests run on Rust only. Never pass these to the native kernel.
            for sql in ("select * from notes", "select * from sqlite_schema", "pragma database_list",
                        "select randomblob(1)", "select rowid from blocks", "select current_timestamp",
                        "select * from blocks limit 257", "select 1; select 2"):
                for path, body in ((ROUTE, dict(stmt=sql)), (SEARCH, dict(stmt=sql, excludeIDs=[], embedBlockID=P1))):
                    result = http(path, body)
                    assert result["code"] != 0 and result["data"] is None
                    assert result == query(cli, db, path, body)
    if errors:
        for error in errors[::2][:30]:
            print(str(error)[:320])
        raise AssertionError(f"{len(errors)} mismatched SQL responses")


if __name__ == "__main__":
    for big in (False, True):
        with tempfile.TemporaryDirectory(prefix="native-sql-") as tmp:
            run(Path(tmp), big)
    print(f"{len(CASES)} requests across 3 routes matched Go, CLI and HTTP")
