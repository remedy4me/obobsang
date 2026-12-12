//! Companion to tests/web_export_compat.py including the real worker path.
use obobsang::{Store, math, web_export::Options};
use std::{error::Error, path::PathBuf};
fn main() -> Result<(), Box<dyn Error>> {
    if std::env::args().nth(1).as_deref() == Some(math::WORKER_FLAG) {
        math::worker()?;
        return Ok(());
    }
    let folder = PathBuf::from(std::env::args_os().nth(1).expect("fixture directory"));
    let mut store = Store::open(":memory:")?;
    let book = store.import_workspace(&folder.join("source"))?.books[0];
    let root = store
        .tree(book)?
        .into_iter()
        .find(|p| p.parent.is_none())
        .unwrap()
        .id;
    for tree in [false, true] {
        let preview = store.preview_html(root, 1, tree)?;
        assert_eq!(preview.images.len(), 1);
        let options = Options {
            tree,
            token: preview.token,
            images: if tree { vec![0] } else { vec![] },
            links: false,
            toc: true,
        };
        let job = store.prepare_html(root, 1, options)?;
        job.save(&folder.join(if tree { "tree" } else { "single" }))?;
    }
    Ok(())
}
