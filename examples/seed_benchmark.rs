//! Build a new, independent test profile without altering the source workspace.
use obobsang::Store;
use std::{env, fs, path::PathBuf};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut args = env::args_os().skip(1);
    let source = PathBuf::from(args.next().ok_or("需要指南目录")?).canonicalize()?;
    let output = PathBuf::from(args.next().ok_or("需要全新的测试目录")?);
    fs::create_dir(&output)?;
    let mut db = Store::open(output.join("notes.sqlite"))?;
    let report = db.import_workspace(&source)?;
    println!("{report:?}");
    Ok(())
}
