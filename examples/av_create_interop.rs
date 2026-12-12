//! Driver for tests/av_create_compat.py. Input and output are isolated copies.
use obobsang::{Result, Store, av::DatabaseSource as Source};
use serde_json::json;
use std::{env, path::PathBuf};

fn main() -> Result<()> {
    let mut args = env::args_os().skip(1);
    let root = PathBuf::from(args.next().unwrap());
    let mut db = Store::open(":memory:")?;
    let book = db.import_workspace(&root.join("source"))?.books[0];
    let note = db.tree(book)?[0].id;
    let catalog = db.database_catalog(note, 1)?;
    if let Some(av) = args.next() {
        let av = av.to_str().unwrap();
        let file = catalog.databases.iter().find(|v| v.id == av).unwrap().file;
        let t = db.table(file)?;
        let doc = db.document(note, 1)?;
        let mut views = vec![];
        for block in doc["Children"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|b| b["AttributeViewID"] == av)
        {
            let mapping = db.database_view(note, 1, block["ID"].as_str().unwrap())?;
            assert_eq!(mapping.file, file);
            views.push(mapping.view);
        }
        let rows = t
            .rows
            .iter()
            .map(|r| (&r.id, &r.cells[0].text))
            .collect::<Vec<_>>();
        println!("{}", json!({"name":t.name,"views":views,"rows":rows}));
        return Ok(());
    }
    let native = &catalog.databases[0];
    let mirror = db.insert_database(
        note,
        1,
        catalog.blocks,
        Source::Existing {
            file: native.file,
            file_revision: native.revision,
            view: native.views[0].id.clone(),
        },
    )?;
    let inserted = db.insert_database(
        note,
        2,
        catalog.blocks + 1,
        Source::Create {
            name: "任务".into(),
            primary: "事项".into(),
            select: "状态".into(),
        },
    )?;
    db.export_current(book, &root.join("blank"))?;
    let file = inserted.file;
    let row = db.add_table_row(file, 1, "联测")?;
    db.rename_database(file, 2, "项目清单")?;
    let view = db.add_table_view(file, 3, "复核")?;
    let again = db.insert_database(
        note,
        3,
        catalog.blocks + 2,
        Source::Existing {
            file,
            file_revision: 4,
            view,
        },
    )?;
    let doc = db.document(note, 4)?;
    let key = &doc["Children"][catalog.blocks + 1]["AttributeViewID"];
    db.export_snapshot(book, &root.join("snapshot"))?;
    db.export_current(book, &root.join("current"))?;
    println!(
        "{}",
        json!({"id":key,"mirror":mirror,"new":inserted,"again":again,"row":row})
    );
    Ok(())
}
