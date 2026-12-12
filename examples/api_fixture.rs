//! Build the native API comparison database only at a new path.
use obobsang::Store;
use std::{env, fs::OpenOptions, path::PathBuf};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut args = env::args_os().skip(1);
    let root = PathBuf::from(args.next().ok_or("缺少样本工作空间")?);
    let db = PathBuf::from(args.next().ok_or("缺少测试数据库路径")?);
    OpenOptions::new().create_new(true).write(true).open(&db)?;
    let mut store = Store::open(db)?;
    eprintln!("{:?}", store.import_workspace(&root)?);
    Ok(())
}
