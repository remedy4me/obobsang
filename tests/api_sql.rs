//! Only the new in-memory projection receives the negative SQL cases.
// The native differential uses an isolated fixture and SELECT only.
use obobsang::{Store, book_state::Change};
use serde_json::{Value, json};
use std::{fs, path::Path};
use tempfile::tempdir;

const DOC: &str = "20261027110100-doc0001";
const BOX: &str = "20261027110000-box0001";
const DEST: &str = "20261027110200-doc0002";
const BOX2: &str = "20261027110000-box0002";
const P: &str = "20261027110101-para001";
const H: &str = "20261027110102-head001";
const DEF: &str = "20261027110201-para002";
const API: &str = "/api/query/sql";
const GET: &str = "/api/search/getEmbedBlock";
const SEARCH: &str = "/api/search/searchEmbedBlock";

fn note(root: &Path, folder: &str, id: &str, title: &str, children: Value) {
    let path = root.join(folder);
    fs::create_dir_all(path.join(".siyuan")).unwrap();
    fs::write(
        path.join(".siyuan/conf.json"),
        json!({"name":folder}).to_string(),
    )
    .unwrap();
    fs::write(
        path.join(format!("{id}.sy")),
        json!({"ID":id,"Type":"NodeDocument","Spec":"2",
 "Properties":{"id":id,"type":"doc","title":title},"Children":children})
        .to_string(),
    )
    .unwrap()
}
fn seed(root: &Path) {
    note(
        root,
        BOX,
        DOC,
        "Main",
        json!([
        {"ID":H,"Type":"NodeHeading","HeadingLevel":1,"Properties":{"id":H},
        "Children":[{"Type":"NodeText","Data":"Heading"}]},
        {"ID":P,"Type":"NodeParagraph","Properties":{"id":P,"bookmark":"公开","custom-x":"test"},
        "Children":[{"Type":"NodeTextMark","TextMarkType":"block-ref","TextMarkBlockRefID":DEF,
        "TextMarkBlockRefSubtype":"s","TextMarkTextContent":"other"},
        {"Type":"NodeTextMark","TextMarkType":"tag","TextMarkTextContent":"read"}]}
        ]),
    );
    note(
        root,
        BOX2,
        DEST,
        "PrivateTitle",
        json!([
        {"ID":DEF,"Type":"NodeParagraph","Properties":{"id":DEF,"memo":"PrivateMemo"},
        "Children":[{"Type":"NodeText","Data":"PrivateContent"}]}
        ]),
    );
}
fn sql(s: &Store, stmt: &str) -> Vec<Value> {
    s.query_sql(stmt)
        .unwrap_or_else(|e| panic!("{stmt}: {e}"))
        .data
}
fn denied(s: &Store, stmt: &str) {
    for (path, body) in [
        (API, json!({"stmt":stmt})),
        (API, json!({"stmt":stmt,"mode":"readonly"})),
        (
            SEARCH,
            json!({"embedBlockID":P,"stmt":stmt,"excludeIDs":[]}),
        ),
    ] {
        let result = s.api(path, &body);
        assert_ne!(result["code"], 0, "{path} accepted {stmt}: {result}");
        assert!(result["data"].is_null(), "{result}");
    }
}
#[test]
fn only_the_public_projection_is_queryable() {
    let root = tempdir().unwrap();
    let dir = root.path().join("data");
    seed(&dir);
    let db = root.path().join("db");
    let mut s = Store::open(&db).unwrap();
    s.import_workspace(&dir).unwrap();
    let check = rusqlite::Connection::open(&db).unwrap();
    check
        .execute_batch(
            "CREATE TABLE blocks(private_value TEXT);INSERT INTO blocks VALUES('never visible')",
        )
        .unwrap();
    let version = || {
        check
            .pragma_query_value(None, "data_version", |r| r.get::<_, i64>(0))
            .unwrap()
    };
    let before = version();
    assert_eq!(
        sql(&s, "select count(*) n from blocks"),
        vec![json!({"n":5})]
    );
    assert_eq!(
        sql(
            &s,
            "select distinct block_id from attributes where name='bookmark'"
        ),
        vec![json!({"block_id":P})]
    );
    assert_eq!(
        sql(
            &s,
            "select b.id from refs r join blocks b on r.def_block_id=b.id"
        ),
        vec![json!({"id":DEF})]
    );
    assert_eq!(
        sql(&s, "select id from blocks where tag like '%#read#%'"),
        vec![json!({"id":P})]
    );
    assert_eq!(
        sql(&s, "select count(*) as n from spans"),
        vec![json!({"n":2})]
    );
    assert_eq!(
        sql(&s, "select ';not a statement' label; -- limit 1"),
        vec![json!({"label":";not a statement"})]
    );
    for stmt in [
        "select private_value from blocks",
        "select * from notes",
        "select * from history",
        "select * from resources",
        "select * from workspaces",
        "select * from sqlite_schema",
        "select * from main.blocks",
        "select * from temp.blocks",
        "select * from parents",
        "select rowid from blocks",
        "select oid from blocks",
        "select _rowid_ from blocks",
        "select * from pragma_database_list",
        "select * from dbstat",
        "pragma database_list",
        "select * from blocks where id in (select id from notes)",
        "select * from blocks union select * from blocks",
        "values (1)",
        "select current_timestamp",
        "select current_date",
        "select sqlite_version()",
        "select last_insert_rowid()",
        "select changes()",
        "select random()",
        "select getenv('X')",
        "select load_extension('disabled')",
        "select readfile('disabled')",
        "select writefile('disabled','x')",
        "attach ':memory:' as x",
        "detach x",
        "begin",
        "commit",
        "rollback",
        "vacuum",
        "create table x(y)",
        "update blocks set content='x'",
        "replace into blocks values(1)",
        "delete from blocks",
        "insert into blocks values(1)",
        "drop table blocks",
        "select id from blocks; update blocks set name='changed'",
        "/* select */ pragma query_only=off",
        "select 1; -- one\n select 2",
        "select 1 /*",
        "select '\0' a",
        "select ?1",
        "select :param",
        "explain query plan select * from blocks",
        "select 1 collate nocase",
    ] {
        denied(&s, stmt)
    }
    for mode in ["multiple", "other"] {
        assert_ne!(
            s.api(API, &json!({"mode":mode,"stmt":"select 1"}))["code"],
            0
        )
    }
    assert_eq!(version(), before);
    assert_eq!(
        check
            .query_row("SELECT private_value FROM blocks", [], |r| r
                .get::<_, String>(0))
            .unwrap(),
        "never visible"
    )
}

#[test]
fn a_single_reader_observes_commits_and_never_uses_hidden_trees() {
    let tmp = tempdir().unwrap();
    let db = tmp.path().join("db");
    let data = tmp.path().join("data");
    seed(&data);
    let mut writer = Store::open(&db).unwrap();
    let report = writer.import_workspace(&data).unwrap();
    let book = report.books[1];
    let note = writer.tree(book).unwrap()[0].id;
    let s = Store::read_only(&db).unwrap();
    let check = |active: bool| {
        let defs = sql(
            &s,
            "select id,content from blocks where content='PrivateContent'",
        );
        assert_eq!(!defs.is_empty(), active);
        let refs = sql(&s, "select * from refs");
        assert_eq!(refs[0]["def_block_root_id"], if active { DEST } else { "" });
        assert_eq!(
            refs[0]["def_block_parent_id"],
            if active { DEST } else { "" }
        );
        assert_eq!(refs[0]["def_block_id"], DEF);
        let attrs = sql(&s, "select value from attributes where name='memo'");
        assert_eq!(!attrs.is_empty(), active);
        for (path, body) in [
            (GET, json!({"embedBlockID":P,"includeIDs":[DEF]})),
            (
                SEARCH,
                json!({"embedBlockID":P,"stmt":format!("select * from blocks where id='{DEF}'"),"excludeIDs":[]}),
            ),
        ] {
            let v = s.api(path, &body);
            assert_eq!(v["code"], 0, "{v}");
            assert_eq!(v.to_string().contains("PrivateContent"), active);
            assert_eq!(
                v["data"]["blocks"].as_array().unwrap().len(),
                usize::from(active)
            )
        }
    };
    check(true);
    writer.trash(note, 1, true).unwrap();
    check(false);
    writer.trash(note, 2, false).unwrap();
    check(true);
    for (action, visible) in [
        (Change::Close, false),
        (Change::Open, true),
        (Change::Trash, false),
    ] {
        writer
            .change_book(book, &writer.book_catalog().unwrap().stamp, action)
            .unwrap();
        check(visible)
    }
}
#[test]
fn bounded_grammar_and_result_size_never_return_partial_data() {
    let tmp = tempdir().unwrap();
    let content = "x".repeat(24 * 1024);
    note(
        tmp.path(),
        BOX,
        DOC,
        "Large",
        Value::Array(
            (0..94)
                .map(|n| {
                    json!({"ID":format!("20261027110000-doc{n:04}"),"Type":"NodeParagraph",
 "Children":[{"Type":"NodeText","Data":if n<74{&content}else{"short"}}]})
                })
                .collect(),
        ),
    );
    let mut s = Store::open(":memory:").unwrap();
    s.import_workspace(tmp.path()).unwrap();
    let page = s.query_sql("select id from blocks").unwrap();
    assert_eq!(
        (page.limit, page.truncated, page.data.len()),
        (64, true, 64)
    );
    let page = s
        .query_sql("select id from blocks order by id limit 90")
        .unwrap();
    assert_eq!(
        (page.limit, page.truncated, page.data.len()),
        (0, false, 90)
    );
    for stmt in [
        "select content,markdown,content as again from blocks limit 100",
        "select id from blocks limit 257",
        "select id from blocks limit -1",
        "select * from blocks limit 1 offset 1000000",
        "select * from blocks limit 257,1",
        "select * from blocks limit 1+5",
        "select * from blocks limit abs(1)",
        "select * from blocks, blocks",
        "select * from blocks a join blocks b on a.id=a.id",
        "select * from blocks a cross join blocks b",
        "select * from blocks a join blocks b on a.type=b.type",
        "select group_concat(content) from blocks",
        "select hex(zeroblob(100000))",
        "select printf('%s',1)",
        "select randomblob(10)",
        "select 1 where 'x' like '%%%x'",
        "with recursive q(x) as (values(1) union all select x+1 from q) select * from q",
    ] {
        denied(&s, stmt)
    }
    denied(&s, &format!("select '{}'", "x".repeat(8192)));
    denied(
        &s,
        &format!("select {}1{}", "abs(".repeat(25), ")".repeat(25)),
    );
    assert_eq!(
        sql(&s, "select count(*) n from blocks"),
        vec![json!({"n":95})]
    );
}

#[test]
fn embed_queries_use_only_full_block_rows_and_never_run_scripts() {
    let tmp = tempdir().unwrap();
    note(
        tmp.path(),
        BOX,
        DOC,
        "Preview",
        json!([
        {"ID":H,"Type":"NodeBlockQueryEmbed","Children":[{"Type":"NodeBlockQueryEmbedScript","Data":"select * from blocks"}]},
        {"ID":P,"Type":"NodeParagraph","Children":[{"Type":"NodeText","Data":"<script>blocked</script>"}]}
        ]),
    );
    let mut s = Store::open(":memory:").unwrap();
    s.import_workspace(tmp.path()).unwrap();
    let direct = s.api(GET, &json!({"embedBlockID":H,"includeIDs":[H,P,P]}));
    let blocks = direct["data"]["blocks"].as_array().unwrap();
    assert_eq!(blocks.len(), 1);
    assert!(
        blocks[0]["block"]["content"]
            .as_str()
            .unwrap()
            .contains("&lt;script&gt;")
    );
    let selected = s.api(
        SEARCH,
        &json!({"embedBlockID":H,"stmt":"select * from blocks where type='p'","excludeIDs":[]}),
    );
    assert_eq!(direct, selected);
    for stmt in [
        "select id from blocks",
        "select * from blocks where type='query_embed'",
    ] {
        assert_eq!(
            s.api(
                SEARCH,
                &json!({"embedBlockID":H,"stmt":stmt,"excludeIDs":[]})
            )["data"]["blocks"],
            json!([])
        )
    }
}

#[test]
fn costly_correlated_queries_are_interrupted_without_poisoning_the_store() {
    let dir = tempdir().unwrap();
    note(
        dir.path(),
        BOX,
        DOC,
        "Many",
        Value::Array(
            (0..1600)
                .map(|n| {
                    json!({"ID":format!("20260101000000-key{n:04}"),"Type":"NodeParagraph",
 "Children":[{"Type":"NodeText","Data":format!("row {n}")}]})
                })
                .collect(),
        ),
    );
    let mut s = Store::open(":memory:").unwrap();
    s.import_workspace(dir.path()).unwrap();
    let v=s.api(API,&json!({"stmt":"SELECT count(*) FROM blocks b WHERE EXISTS (SELECT 1 FROM blocks a WHERE a.content=b.id)"}));
    assert_eq!(v["code"], -1, "{v}");
    assert!(v["msg"].as_str().unwrap().contains("上限"), "{v}");
    assert_eq!(
        sql(&s, "select count(*) n from blocks"),
        vec![json!({"n":1601})]
    )
}
