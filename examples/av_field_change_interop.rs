//! Disposable driver for tests/av_field_change_compat.py.
use obobsang::{Result, Store, av::FieldChange};
use serde_json::json;
use std::{env, path::PathBuf};
const AV: &str = "20240208155918-uylgwbj.json";
const GENRE: &str = "20240208160021-bpcl3hm";
const STATUS: &str = "20261025000000-status1";
const EMPTY: &str = "20261212080000-column2";
const CHOICE: &str = "20261212080000-column3";
const DROP: &str = "20261212080000-column1";
fn main() -> Result<()> {
    let mut args = env::args_os().skip(1);
    let dir = PathBuf::from(args.next().unwrap());
    let mut db = Store::open(":memory:")?;
    let book = db.import_workspace(&dir.join("source"))?.books[0];
    let id = db
        .resources(book)?
        .into_iter()
        .find(|r| r.path.ends_with(AV))
        .unwrap()
        .id;
    if args.next().is_some() {
        let table = db.table(id)?;
        println!(
            "{}",
            json!({"fields":table.fields,"options":table.option_fields})
        );
        return Ok(());
    }
    let blocker = db.preview_field_change(
        id,
        1,
        FieldChange::Delete {
            field: GENRE.into(),
        },
    )?;
    assert!(blocker.token.is_none() && !blocker.blockers.is_empty());
    let mut plans = vec![];
    for (stage, req) in [
        (
            "single",
            FieldChange::Merge {
                field: STATUS.into(),
                old: "待审核".into(),
                into: "已完成".into(),
                remove_old: false,
            },
        ),
        (
            "multi",
            FieldChange::Merge {
                field: GENRE.into(),
                old: "获奖".into(),
                into: "改编".into(),
                remove_old: true,
            },
        ),
        ("delete", FieldChange::Delete { field: DROP.into() }),
        (
            "empty",
            FieldChange::Convert {
                field: EMPTY.into(),
                into: "number".into(),
            },
        ),
        (
            "narrow",
            FieldChange::Convert {
                field: CHOICE.into(),
                into: "select".into(),
            },
        ),
        (
            "widen",
            FieldChange::Convert {
                field: CHOICE.into(),
                into: "mSelect".into(),
            },
        ),
    ] {
        let revision = db.table(id)?.revision;
        let preview = db.preview_field_change(id, revision, req.clone())?;
        assert!(preview.blockers.is_empty(), "{stage} {preview:?}");
        let mut result = db.apply_field_change(id, revision, req, preview.token.unwrap())?;
        result.token = None;
        plans.push(result);
        db.export_current(book, &dir.join(stage))?;
    }
    db.export_snapshot(book, &dir.join("snapshot"))?;
    println!("{}", json!({"blocked":blocker.blockers,"plans":plans}));
    Ok(())
}
