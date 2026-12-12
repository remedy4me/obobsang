//! Synthetic round trip for tests/resource_ops_compat.py.
use obobsang::{Store, assets::AssetChange};
use std::{error::Error, path::PathBuf};
fn main() -> Result<(), Box<dyn Error>> {
    let mut args = std::env::args_os().skip(1);
    let source = PathBuf::from(args.next().unwrap());
    let dest = PathBuf::from(args.next().unwrap());
    let mut store = Store::open(":memory:")?;
    let book = store.import_workspace(&source)?.books[0];
    let groups = store.duplicate_assets(book)?;
    assert_eq!(groups.len(), 1);
    let files = &groups[0];
    assert_eq!(files.len(), 2);
    let id = files.iter().find(|f| !f.path.contains("keep-")).unwrap().id;
    let change = if args.next().is_none() {
        AssetChange::Rename {
            id,
            name: "归档".into(),
        }
    } else {
        AssetChange::Reuse {
            id,
            target: files.iter().find(|f| f.id != id).unwrap().id,
        }
    };
    let p = store.preview_asset_change(book, &change)?;
    assert_eq!(p.impacts.len(), 1);
    assert_eq!(p.impacts[0].links, 2);
    store.apply_asset_change(book, &change, &p.key, &p.token)?;
    store.export_current(book, &dest)?;
    println!("{}", p.new);
    Ok(())
}
