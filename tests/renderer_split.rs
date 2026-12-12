//! Headless complement to renderer_desktop.py --case split. Use the real
//! on-disk Store, editor bindings and journal, without linking a WebView.
#[path = "../src/renderer/recovery.rs"]
mod recovery;

use obobsang::{Error, Store, api::renderer::Editors, block_dom};
use recovery::Journal;
use serde_json::{Value, json};

// The journal calls the desktop host's failure mapper. Keep the reason
// observable here so a malformed operation cannot pass as a stale revision.
fn failure(error: Error) -> Value {
    json!({"code": -1, "conflict": matches!(error, Error::Conflict)})
}

const ROOT: &str = "20261020123000-d005000";
const BLOCK: &str = "20261020123000-a005000";
const NEXT: &str = "20261020123000-d005001";

fn paragraph(id: &str, text: &str) -> Value {
    json!({"ID":id,"Type":"NodeParagraph","Properties":{"id":id,"updated":"20261020123000"},
           "Children":[{"Type":"NodeText","Data":text}]})
}

fn document(root: &str, id: &str, text: &str) -> String {
    json!({"ID":root,"Type":"NodeDocument","Spec":"2","Properties":{"id":root,"title":text},
           "Children":[paragraph(id, text)]})
    .to_string()
}

fn edit(session: &str, from: &str, to: &str) -> Value {
    let update = |text: &str| json!({"action":"update","id":BLOCK,"data":block_dom::render(&paragraph(BLOCK, text)).unwrap()});
    json!({"app":"desktop","session":session,"reqId":1744201752314_i64,
           "transactions":[{"doOperations":[update(to)],"undoOperations":[update(from)]}]})
}

#[test]
fn stale_split_edit_survives_page_switch_and_reopening_both_databases() {
    let profile = tempfile::tempdir().unwrap();
    let path = profile.path().join("notes.sqlite");
    let mut store = Store::open(&path).unwrap();
    let rows = store
        .import(
            1,
            vec![
                document(ROOT, BLOCK, "原文"),
                document(NEXT, "20261020123000-a005001", "另一页"),
            ],
        )
        .unwrap();
    store.renderer_prepare().unwrap();
    let journal = Journal::new(profile.path()).unwrap();
    let mut editors = Editors::default();
    let open = |id: &str, session: &str| json!({"id":id,"obobsangSession":session});
    for session in ["left", "right"] {
        editors.open(&store, &open(ROOT, session)).unwrap();
    }
    let saved = journal.submit(&store, &mut editors, &edit("left", "原文", "左侧已保存"));
    assert_eq!(saved["code"], 0);
    assert_eq!(journal.list(&store).unwrap(), json!([]));
    let revision = store.get(rows[0]).unwrap().revision;

    // A new tab may already be active when the right editor's queued write
    // arrives. It must remain bound to the old page and its old revision.
    editors.open(&store, &open(NEXT, "new-tab")).unwrap();
    let draft = edit("right", "原文", "右侧待找回");
    let rejected = journal.submit(&store, &mut editors, &draft);
    assert_eq!(rejected["conflict"], true, "{rejected}");
    let id = rejected["obobsangRecovery"].as_i64().unwrap();
    editors.close("right");
    drop((editors, journal, store));

    let store = Store::open(path).unwrap();
    store.renderer_prepare().unwrap();
    let journal = Journal::new(profile.path()).unwrap();
    let visible = journal.list(&store).unwrap();
    assert_eq!(visible.as_array().unwrap().len(), 1);
    assert_eq!(visible[0]["root"], ROOT);
    assert_eq!(visible[0]["id"], id);
    let item = journal.read(&store, &json!({"id":id}), false).unwrap();
    assert_eq!(item["text"], "右侧待找回");
    assert_eq!(
        serde_json::from_str::<Value>(item["source"].as_str().unwrap()).unwrap(),
        draft["transactions"][0]["doOperations"]
    );
    let note = store.get(rows[0]).unwrap();
    assert_eq!(note.revision, revision);
    assert!(note.body.contains("左侧已保存"));
    assert!(!note.body.contains("右侧待找回"));
    assert_eq!(
        store.document(rows[0], revision).unwrap()["Children"][0]["Children"][0]["Data"],
        "左侧已保存"
    );
    assert_eq!(store.get(rows[1]).unwrap().body, "另一页");
}
