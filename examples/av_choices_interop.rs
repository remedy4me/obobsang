//! Invoked by tests/av_choices_compat.py on its temporary guide copy.
use obobsang::{Store, av::CellEdit};
use std::path::PathBuf;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut args = std::env::args_os().skip(1);
    let input = PathBuf::from(args.next().ok_or("missing staged input")?);
    let output = PathBuf::from(args.next().ok_or("missing export destination")?);
    let mut db = Store::open(":memory:")?;
    let book = db.import_workspace(&input)?.books[0];
    let resource = db
        .resources(book)?
        .into_iter()
        .find(|r| r.path.ends_with("storage/av/20240208155918-uylgwbj.json"))
        .ok_or("missing guide Books database")?;
    let table = db.table(resource.id)?;
    let column = |kind: &str| {
        table
            .columns
            .iter()
            .position(|c| c.kind == kind)
            .expect("missing guide column")
    };
    let title = column("block");
    let mut edits = vec![];
    for (name, status, genres) in [
        ("三体", vec!["已完成"], vec!["科幻", "获奖"]),
        ("海底两万里", vec!["待审核"], vec![]),
        ("流浪地球", vec![], vec!["改编", "科幻"]),
    ] {
        let row = table
            .rows
            .iter()
            .find(|r| r.cells[title].text == name)
            .ok_or("missing guide row")?;
        for (kind, labels) in [("select", status), ("mSelect", genres)] {
            let index = column(kind);
            assert!(row.cells[index].editable, "cannot edit {name}/{kind}");
            edits.push(CellEdit {
                row: row.id.clone(),
                column: table.columns[index].id.clone(),
                text: serde_json::to_string(&labels)?,
            });
        }
    }
    db.save_table(resource.id, table.revision, edits)?;
    assert_eq!(db.table(resource.id)?.revision, table.revision + 1);
    db.export_current(book, &output)?;
    Ok(())
}
