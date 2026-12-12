//! Only called by tests/templates_compat.py with a synthetic temporary workspace.
use obobsang::Store;
use serde_json::json;
use std::{collections::BTreeMap, env, path::PathBuf};
fn main() {
    let mut args = env::args_os().skip(1);
    let source = PathBuf::from(args.next().unwrap());
    let out = PathBuf::from(args.next().unwrap());
    let mut db = Store::open(out.join("local.sqlite")).unwrap();
    let book = db.import_workspace(&source).unwrap().books[0];
    let mut rendered = BTreeMap::new();
    for template in db.templates(book).unwrap() {
        if template.path.starts_with("templates/case-") {
            rendered.insert(
                template.path,
                db.render_template(book, template.id).unwrap(),
            );
        }
    }
    let mut days = vec![];
    for date in ["2024-02-29", "2021-01-03", "2026-10-31"] {
        let params = json!({"notebook":"20261027110000-box0001","date":date});
        let endpoint = "/api/filetree/getDailyNoteInfo";
        let before = db.api(endpoint, &params);
        let id = db.daily(book, date).unwrap();
        let note = db.get(id).unwrap();
        assert_eq!(id, db.daily(book, date).unwrap());
        assert_eq!(note.revision, db.get(id).unwrap().revision);
        let after = db.api(endpoint, &params);
        days.push(json!({"date":date,"before":before,"after":after}));
    }
    db.export_current(book, &out.join("current")).unwrap();
    db.export_snapshot(book, &out.join("snapshot")).unwrap();
    println!("{}", json!({"expressions":rendered,"days":days}));
}
