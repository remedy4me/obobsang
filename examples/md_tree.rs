//! Imports the supplied isolated fixture, prints the manifest and emits a
//! portable bundle plus (optionally) a native data directory for verification.
#[cfg(target_os = "linux")]
fn main() -> Result<(), Box<dyn std::error::Error>> {
    use obobsang::{
        Store,
        md_tree::{Destination, Selection},
    };
    let mut args = std::env::args_os().skip(1).map(std::path::PathBuf::from);
    let input = args.next().unwrap();
    let output = args.next().unwrap();
    let db = Store::open(":memory:")?;
    let to = Destination {
        book: 1,
        parent: None,
        wrap: false,
    };
    let plan = db.preview_md_folder(&input, &to)?;
    let ids = db.import_md_folder(
        &input,
        &to,
        &Selection {
            token: plan.token.clone(),
            files: (0..plan.files.len()).collect(),
        },
    )?;
    let preview = db.preview_md_export(ids[0], 2, true)?;
    db.export_md_tree(
        ids[0],
        2,
        true,
        &Selection {
            token: preview.token.clone(),
            files: (0..preview.files.len()).collect(),
        },
        &output,
    )?;
    if let Some(dest) = args.next() {
        db.export_current(1, &dest)?;
    }
    println!("{}", serde_json::json!({"input":plan,"export":preview}));
    Ok(())
}
#[cfg(not(target_os = "linux"))]
fn main() {}
