//! Driver for tests/av_manage_compat.py. The original guide remains read-only.
use obobsang::{
    Result, Store,
    av::{ViewAction as Action, ViewChange, ViewContext},
};
use serde_json::json;
use std::{env, path::PathBuf};
const AV: &str = "20240208155918-uylgwbj.json";
const TB: &str = "20261027000000-avtab01";
fn main() -> Result<()> {
    let mut args = env::args_os().skip(1);
    let root = PathBuf::from(args.next().unwrap());
    let mut db = Store::open(":memory:")?;
    let book = db.import_workspace(&root.join("source"))?.books[0];
    let note = db.tree(book)?[0].id;
    let id = db
        .resources(book)?
        .into_iter()
        .find(|r| r.path.ends_with(AV))
        .unwrap()
        .id;
    let table = db.table(id)?;
    let mapping = db.database_view(note, 1, TB)?;
    if args.next().is_some() {
        println!(
            "{}",
            json!({"view":mapping.view,"order":table.view_order,"names":table.views.iter().map(|v|&v.name).collect::<Vec<_>>()})
        );
        return Ok(());
    }
    let mut steps = vec![];
    let mut copies = vec![];
    let mut apply = |view: &str, action: Action| -> Result<String> {
        let revision = db.get(note)?.revision;
        let req = ViewChange {
            view: view.into(),
            action,
            context: Some(ViewContext {
                note,
                revision,
                block: TB.into(),
            }),
        };
        let version = db.table(id)?.revision;
        let preview = db.preview_view_change(id, version, req.clone())?;
        let plan = db.apply_view_change(id, version, req.clone(), preview.token)?;
        steps.push(json!({"view":view,"action":req.action,"next":plan.next,"layout":plan.layout}));
        db.export_current(book, &root.join(format!("step{}", steps.len())))?;
        Ok(plan.next)
    };
    for (i, v) in table.view_order.iter().enumerate() {
        copies.push(apply(
            v,
            Action::Duplicate {
                name: format!("副本{}", i + 1),
            },
        )?);
    }
    assert_eq!(copies.len(), 4);
    apply(&copies[1], Action::Move { after: None })?;
    apply(
        &copies[0],
        Action::Move {
            after: Some(copies[1].clone()),
        },
    )?;
    apply(
        &copies[0],
        Action::Rename {
            name: "复核".into(),
        },
    )?;
    apply(&copies[3], Action::Delete)?;
    db.export_snapshot(book, &root.join("snapshot"))?;
    println!("{}", json!({"steps":steps,"copies":copies}));
    Ok(())
}
