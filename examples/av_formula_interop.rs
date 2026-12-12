//! Driver for tests/av_formula_compat.py.
use obobsang::{
    Result, Store,
    av::{CellEdit, FormulaEdit, Table},
};
use serde_json::{Value, json};
use std::{env, path::PathBuf};
const AV: &str = "20240208155918-uylgwbj.json";
const VIEW: &str = "20240208155918-7wjzu7p";
const BOARD: &str = "20261205000000-board01";
const MONTH: &str = "20261205000000-dates01";
const PRICE: &str = "20261213000000-price01";
const TOTAL: &str = "20261213000000-total01";
const FIRST: &str = "20240208155931-cr0e00b";
fn summary(t: &Table) -> Value {
    let mut result = json!({});
    for status in &t.formulas {
        assert!(status.error.is_none(), "{status:?}");
        let Some(i) = t.columns.iter().position(|col| col.id == status.id) else {
            continue;
        };
        for row in &t.rows {
            result[&row.id][&status.id] = json!(row.cells[i].text);
        }
    }
    result
}
fn projection(db: &Store, id: i64) -> Result<Value> {
    let table = db.table_view(id, VIEW)?;
    let gallery = db.gallery_view(id, &table.galleries[0].id)?;
    let board = db.visual_view(id, BOARD)?;
    let calendar = db.visual_view(id, MONTH)?.visual.unwrap();
    assert!(calendar.calendar.unwrap().computed && !calendar.can_add);
    let mut events = json!({});
    for (row, item) in calendar.items {
        assert!(!item.date_editable);
        if let Some(start) = item.date.and_then(|d| d.start) {
            events[row] = json!(start);
        }
    }
    Ok(
        json!({"table":summary(&table),"gallery":summary(&gallery),"kanban":summary(&board),"events":events}),
    )
}
fn main() -> Result<()> {
    let root = PathBuf::from(env::args_os().nth(1).unwrap());
    let mut db = Store::open(":memory:")?;
    let book = db.import_workspace(&root.join("source"))?.books[0];
    let id = db
        .resources(book)?
        .into_iter()
        .find(|r| r.path.ends_with(AV))
        .unwrap()
        .id;
    let mut result = json!({"before":projection(&db,id)?});
    if let Some(file) = env::args_os().nth(2) {
        let actions: Value = serde_json::from_slice(&std::fs::read(file)?).unwrap();
        let edit = |field: Option<&str>, which: &str| FormulaEdit {
            field: field.map(str::to_owned),
            source: actions[which].as_str().unwrap().into(),
            name: "复核".into(),
        };
        let preview = db.preview_table_formula(id, 1, MONTH, edit(None, "new"))?;
        let new = db.set_table_formula(id, 1, MONTH, edit(None, "new"))?;
        assert_eq!(new.samples, preview.samples);
        result["new"] = json!(new.id);
        db.set_table_formula(id, 2, VIEW, edit(Some(TOTAL), "changed"))?;
        db.export_current(book, &root.join("edited"))?;
        db.save_table(
            id,
            3,
            vec![CellEdit {
                column: PRICE.into(),
                row: FIRST.into(),
                text: "19.25".into(),
            }],
        )?;
        result["after"] = projection(&db, id)?;
        db.export_current(book, &root.join("added"))?;
        db.export_snapshot(book, &root.join("snapshot"))?;
    }
    println!("{result}");
    Ok(())
}
