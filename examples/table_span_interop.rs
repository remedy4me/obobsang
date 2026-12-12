//! Native table round-trip driven by tests/table_span_compat.py.
use obobsang::{Store, blocks::Edit};
use serde_json::{Value, json};
use std::{env, error, fs, path::Path};

type Result<T> = std::result::Result<T, Box<dyn error::Error>>;

fn load(path: &Path) -> Result<(Store, i64, i64)> {
    let mut store = Store::open(":memory:")?;
    let report = store.import_workspace(path)?;
    assert_eq!(report.books.len(), 1);
    let book = report.books[0];
    let tree = store.tree(book)?;
    assert_eq!(tree.len(), 1);
    Ok((store, book, tree[0].id))
}
fn op(edit: Value) -> Edit {
    serde_json::from_value(json!({"kind":"table","edit":edit})).unwrap()
}
fn edit(data: &Path, output: &Path) -> Result<()> {
    fs::create_dir(output)?;
    let (db, book, id) = load(data)?;
    let original = db.original(id)?;
    let initial = db.get(id)?.revision;
    let before = db.document(id, initial)?;
    let merged = db.edit(id, initial, vec![
        op(json!({"kind":"fragment","index":1,"row":1,"column":0,"fragment":1,"text":"新条目🌱"})),
        op(json!({"kind":"fragment","index":1,"row":1,"column":0,"fragment":6,"text":"新引述"})),
        op(json!({"kind":"fragment","index":2,"row":1,"column":0,"fragment":1,"text":"粗体 & 测试"})),
        op(json!({"kind":"insert_column","index":1,"column":0})),
        op(json!({"kind":"merge","index":1,"row":1,"column":0,"columns":2,"rows":1})),
        op(json!({"kind":"merge","index":2,"row":1,"column":0,"columns":2,"rows":2})),
    ])?;
    db.export_current(book, &output.join("merged"))?;
    let expanded = db.edit(
        id,
        merged,
        vec![
            op(json!({"kind":"insert_row","index":2,"row":2})),
            op(json!({"kind":"insert_column","index":2,"column":1})),
            op(json!({"kind":"align","index":2,"column":1,"align":3})),
        ],
    )?;
    db.export_current(book, &output.join("expanded"))?;
    let moved = db.edit(
        id,
        expanded,
        vec![
            op(json!({"kind":"delete_row","index":2,"row":1})),
            op(json!({"kind":"delete_column","index":2,"column":0})),
        ],
    )?;
    db.export_current(book, &output.join("moved"))?;
    let split = db.edit(
        id,
        moved,
        vec![
            op(json!({"kind":"split","index":1,"row":1,"column":0})),
            op(json!({"kind":"split","index":2,"row":1,"column":0})),
            op(json!({"kind":"cell","index":2,"row":2,"column":1,"text":"拆分后"})),
        ],
    )?;
    db.export_current(book, &output.join("split"))?;
    let restored = db.restore(id, split, initial)?;
    assert_eq!(db.document(id, restored)?, before);
    assert_eq!(db.original(id)?, original);
    Ok(())
}

fn main() -> Result<()> {
    let args: Vec<_> = env::args_os().skip(1).collect();
    match args.as_slice() {
        [flag, inputs @ ..] if flag == "--readback" && !inputs.is_empty() => {
            let mut children: Vec<Value> = Vec::new();
            for path in inputs {
                let (db, _, id) = load(Path::new(path))?;
                let revision = db.get(id)?.revision;
                let doc = db.document(id, revision)?;
                // Native BlockDOM adds leading span IALs and alignment
                // styles. Make sure the imported result remains editable.
                let mut edits = vec![op(
                    json!({"kind":"fragment","index":1,"row":1,"column":0,"fragment":1,"text":"再次编辑"}),
                )];
                if doc["Children"][2]["Children"][1]["Children"][0]["Properties"]["rowspan"]
                    .is_string()
                {
                    edits.push(op(json!({"kind":"split","index":2,"row":1,"column":0})));
                }
                edits.push(op(json!({"kind":"align","index":2,"column":0,"align":1})));
                edits.push(op(
                    json!({"kind":"cell","index":2,"row":2,"column":1,"text":"再次编辑"}),
                ));
                db.edit(id, revision, edits)?;
                children.push(doc);
            }
            println!("{}", serde_json::to_string(&children)?);
            Ok(())
        }
        [data, output] => edit(Path::new(data), Path::new(output)),
        _ => Err("expected DATA NEW_DIRECTORY or --readback DATA...".into()),
    }
}
