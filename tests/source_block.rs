use obobsang::{Error, Store, blocks::Edit, live::Line};
use serde_json::{Value, json};
const CODE: &str = "20261228000001-src0001";
const MATH: &str = "20261228000003-src0003";
const BODY: &str = "20261228000005-src0005";

fn doc() -> Value {
    serde_json::from_str(include_str!("fixtures/source.sy")).unwrap()
}
fn open(root: Value) -> (Store, i64) {
    let mut db = Store::open(":memory:").unwrap();
    let id = db.import(1, vec![root.to_string()]).unwrap()[0];
    (db, id)
}
fn edit(path: &[usize], id: Option<&str>, source: Value) -> Edit {
    serde_json::from_value(json!({"kind":"source_block","path":path,"block":id,"value":source}))
        .unwrap()
}
fn line(path: &[usize], id: Option<&str>, source: Value) -> Line {
    serde_json::from_value(json!({"path":path,"id":id,"parts":[],"source":source})).unwrap()
}
fn code(text: &str, language: &str) -> Value {
    json!({"kind":"code","text":text,"language":language})
}
fn math(text: &str) -> Value {
    json!({"kind":"math","text":text})
}

#[test]
fn preserves_body_identity_custom_fields_language_and_all_fence_copies() {
    let mut root = doc();
    let n = &mut root["Children"][0];
    for (key, value) in [
        ("CodeBlockInfo", json!("anM=")),
        ("CodeBlockFenceChar", json!(96)),
        ("CodeBlockFenceLen", json!(3)),
        ("CodeBlockOpenFence", json!("YGBg")),
        ("CodeBlockCloseFence", json!("YGBg")),
    ] {
        n[key] = value;
    }
    let children = &mut n["Children"];
    for i in [0, 3] {
        children[i]["CodeBlockFenceLen"] = json!(3);
    }
    children[2]["ID"] = json!(BODY);
    children[2]["Properties"] =
        json!({"id":BODY,"updated":"20261228000005","custom-hidden":"保留"});
    children[2]["Extra"] = json!({"future":1});
    let (db, id) = open(root.clone());
    let target = code("中文 🌱\n```\n<&>", "rust");
    let result = db
        .edit_live(
            id,
            1,
            vec![edit(&[0], Some(CODE), target.clone())],
            vec![line(&[0], Some(CODE), target)],
        )
        .unwrap();
    let changed = db.document(id, result.revision).unwrap();
    let block = &changed["Children"][0];
    assert_eq!(block["Properties"]["custom-keep"], "保留");
    assert_eq!(block["ID"], CODE);
    assert_eq!(block["CodeBlockInfo"], "cnVzdA==");
    assert_eq!(
        block["Children"][1]["CodeBlockInfo"],
        block["CodeBlockInfo"]
    );
    assert_eq!(block["CodeBlockFenceLen"], 4);
    assert_eq!(block["CodeBlockOpenFence"], "YGBgYA==");
    assert_eq!(block["CodeBlockCloseFence"], "YGBgYA==");
    for i in [0, 3] {
        assert_eq!(block["Children"][i]["CodeBlockFenceLen"], 4);
        assert_eq!(block["Children"][i]["Data"], "````");
    }
    let leaf = &block["Children"][2];
    assert_eq!(leaf["ID"], BODY);
    assert_eq!(leaf["Data"], "中文 🌱\n```\n<&>");
    assert_eq!(leaf["Extra"], json!({"future":1}));
    assert_eq!(leaf["Properties"]["custom-hidden"], "保留");
    assert_eq!(
        leaf["Properties"]["updated"],
        block["Properties"]["updated"]
    );
    assert_eq!(
        changed["Children"][2]["Children"][1]["TextMarkBlockRefID"],
        CODE
    );
    assert_eq!(db.resolve_block(id, BODY).unwrap(), Some(id));
    let undo = db.restore(id, result.revision, 1).unwrap();
    assert_eq!(db.document(id, undo).unwrap(), root);
    let redo = db.restore(id, undo, result.revision).unwrap();
    assert_eq!(db.document(id, redo).unwrap(), changed);
}

#[test]
fn nested_math_is_raw_latex_and_stale_writes_cannot_replace_it() {
    let (db, id) = open(doc());
    let path = &[1, 1];
    let text = "\\begin{matrix}\na & b \\\\\nc < d\n\\end{matrix}";
    let patch = || {
        db.edit_live(
            id,
            1,
            vec![edit(path, Some(MATH), math(&text.replace('\n', "\r\n")))],
            vec![line(path, Some(MATH), math(text))],
        )
    };
    let saved = patch().unwrap();
    assert!(matches!(patch(), Err(Error::Conflict)));
    let tree = db.document(id, saved.revision).unwrap();
    let quote = &tree["Children"][1];
    assert_eq!(quote["Children"][0]["Type"], "NodeBlockquoteMarker");
    let block = &quote["Children"][1];
    assert_eq!(
        block["Properties"]["updated"],
        quote["Properties"]["updated"]
    );
    assert_eq!(block["Children"][1]["Data"], text);
    assert!(block["Children"][1].get("ID").is_none());
    assert_eq!(saved.ids, [Some(MATH.into())]);
    db.trash(id, saved.revision, true).unwrap();
    assert!(
        db.edit_live(
            id,
            saved.revision,
            vec![edit(path, Some(MATH), math("x"))],
            vec![line(path, Some(MATH), math("x"))]
        )
        .is_err()
    );
}

#[test]
fn a_new_source_can_only_omit_its_id_in_the_creating_batch() {
    let (db, id) = open(doc());
    let create:Edit=serde_json::from_value(json!({"kind":"slash","path":[2],"command":{"action":"code","language":"rust","source":"first"}})).unwrap();
    let next = code("second", "js");
    let result = db
        .edit_live(
            id,
            1,
            vec![create, edit(&[2], None, next.clone())],
            vec![line(&[2], None, next.clone())],
        )
        .unwrap();
    let key = &result.inserted[0];
    assert_eq!(result.ids[0].as_deref(), Some(key.as_str()));
    assert_eq!(
        db.document(id, result.revision).unwrap()["Children"][2]["Children"][2]["Data"],
        "second"
    );
    for wrong in [None, Some(CODE)] {
        assert!(
            db.edit_live(
                id,
                result.revision,
                vec![edit(&[2], wrong, next.clone())],
                vec![line(&[2], Some(key), next.clone())]
            )
            .is_err()
        );
    }
}

#[test]
fn invalid_source_and_projection_abort_the_whole_batch() {
    let (db, id) = open(doc());
    for value in [
        math(""),
        math("a"),
        code("bad\0input", "js"),
        code("x", "javascript:alert(1)"),
        code("x", "mermaid"),
        code(&"x".repeat(262145), "rs"),
        code(&"`".repeat(4096), ""),
    ] {
        assert!(
            db.edit_live(
                id,
                1,
                vec![
                    Edit::Text {
                        path: vec![2, 0],
                        text: "其他改动".into()
                    },
                    edit(&[0], Some(CODE), value.clone())
                ],
                vec![line(&[0], Some(CODE), value)]
            )
            .is_err()
        );
    }
    for value in [math(""), math(&"x".repeat(32769)), code("x", "rs")] {
        assert!(
            db.edit_live(
                id,
                1,
                vec![edit(&[1, 1], Some(MATH), value.clone())],
                vec![line(&[1, 1], Some(MATH), value)]
            )
            .is_err()
        );
    }
    let value = code("let n=1;", "js");
    assert!(
        db.edit_live(
            id,
            1,
            vec![edit(&[0], Some(CODE), value.clone())],
            vec![line(&[0], Some(CODE), code("let n=1;", ""))]
        )
        .is_err()
    );
    assert!(db.edit(id, 1, vec![edit(&[0], Some(CODE), value)]).is_err());
    assert!(db.history(id).unwrap().is_empty());
    assert_eq!(db.document(id, 1).unwrap(), doc());
}

#[test]
fn stale_metadata_unknown_shapes_and_duplicate_ids_are_not_overwritten() {
    for mode in 0..9 {
        let mut root = doc();
        let n = &mut root["Children"][0];
        match mode {
            0 => n["CodeBlockInfo"] = json!("Yw=="),
            1 => n["Children"][0]["Data"] = json!("~~~"),
            2 => n["Children"][1]["ID"] = json!(BODY),
            3 => n["Children"][2]["ID"] = json!(CODE),
            4 => n["Children"][2]["Children"] = json!([{"Type":"FutureNode"}]),
            5 => n["Properties"]["fold"] = json!("1"),
            6 => n["CodeBlockFenceLen"] = json!(4),
            7 => n["Children"][1]["CodeBlockInfo"] = json!("%%%%"),
            _ => n["Children"][1]["CodeBlockInfo"] = json!("bWVybWFpZA=="),
        }
        let (db, id) = open(root.clone());
        let value = code("new", "js");
        assert!(
            db.edit_live(
                id,
                1,
                vec![edit(&[0], Some(CODE), value.clone())],
                vec![line(&[0], Some(CODE), value)]
            )
            .is_err(),
            "mode {mode}"
        );
        assert_eq!(db.document(id, 1).unwrap(), root);
    }
}

#[test]
fn inline_source_escapes_once_and_refuses_composite_or_annotated_marks() {
    let root = doc();
    let command = |text: &str, old: Option<&str>| {
        serde_json::from_value::<Edit>(json!({
        "kind":"inline_object","patch":{"parent":[2],"index":0,"old":old,"value":{"kind":"formula","text":text}}
    })).unwrap()
    };
    let predict = || {
        serde_json::from_value::<Line>(json!({"path":[2],"parts":[
        ["NodeTextMark","inline-math",null],["NodeText",null,"正文"],["NodeTextMark","block-ref",null]
    ]})).unwrap()
    };
    let (db, id) = open(root.clone());
    let result = db
        .edit_live(
            id,
            1,
            vec![
                command("x", None),
                command("a < b \\& c", Some("inline-math")),
            ],
            vec![predict()],
        )
        .unwrap();
    let raw = db.document(id, result.revision).unwrap();
    let shown = db.display_document(id, result.revision).unwrap();
    assert_eq!(
        raw["Children"][2]["Children"][0]["TextMarkInlineMathContent"],
        "a &lt; b \\&amp; c"
    );
    assert_eq!(
        shown["Children"][2]["Children"][0]["TextMarkInlineMathContent"],
        "a < b \\& c"
    );
    assert!(
        db.edit_live(
            id,
            result.revision,
            vec![command("a\nb", Some("inline-math"))],
            vec![predict()]
        )
        .is_err()
    );
    for (k, v) in [
        ("TextMarkType", json!("strong inline-math")),
        ("Properties", json!({"custom-future":"保留"})),
    ] {
        let mut marked = raw.clone();
        marked["Children"][2]["Children"][0][k] = v;
        let (db, id) = open(marked.clone());
        assert!(
            db.edit_live(
                id,
                1,
                vec![command("new", Some("inline-math"))],
                vec![predict()]
            )
            .is_err()
        );
        assert_eq!(db.document(id, 1).unwrap(), marked);
    }
}
