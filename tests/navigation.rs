use obobsang::{Error, Store};
use serde_json::json;

const URL: &str = "siyuan://blocks/20261212012345-abcdef0";
const BLOCK: &str = "20261212012345-abcdef1";

fn doc() -> String {
    json!({"ID":"20261212012345-abcdef0","Type":"NodeDocument","Spec":"2",
        "Children":[{"ID":BLOCK,"Type":"NodeParagraph","Children":[{"Type":"NodeText","Data":"test"}]}]}).to_string()
}

#[test]
fn links_resolve_active_unique_documents_and_blocks() {
    let mut db = Store::open(":memory:").unwrap();
    let id = db.import(1, vec![doc()]).unwrap()[0];
    assert_eq!(db.launch_target(URL).unwrap().id, id);
    let target = db
        .launch_target(&format!("siyuan://blocks/{BLOCK}?focus=1#x"))
        .unwrap();
    assert_eq!((target.id, target.block.as_str()), (id, BLOCK));
    let other = db.add_book("second").unwrap();
    let other_id = db
        .import(other, vec![doc().replace("abcdef0", "abcdef2")])
        .unwrap()[0];
    let shared = format!("siyuan://blocks/{BLOCK}");
    assert!(matches!(db.launch_target(&shared),Err(Error::Invalid(m)) if m.contains("同一块 ID")));
    db.trash(id, 1, true).unwrap();
    assert_eq!(db.launch_target(&shared).unwrap().id, other_id);
    db.trash(other_id, 1, true).unwrap();
    assert!(db.launch_target(&shared).is_err());
}

#[test]
fn rejects_other_schemes_malformed_ids_and_paths() {
    let mut db = Store::open(":memory:").unwrap();
    db.import(1, vec![doc()]).unwrap();
    for link in [
        URL.replace("siyuan", "file"),
        URL.replace("blocks", "foo"),
        format!("{URL}/x"),
        format!("{URL}?x\n"),
        format!("{URL}0"),
        "siyuan://blocks/../../file".into(),
    ] {
        assert!(matches!(
            db.launch_target(&link),
            Err(Error::Invalid("无效的思源块链接"))
        ));
    }
}
