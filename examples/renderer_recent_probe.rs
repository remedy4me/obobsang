//! Differential runner. Only the caller-provided synthetic SiYuan fixture is
//! read. Notes and view storage are isolated in a private temporary profile.
use obobsang::{Store, renderer_recent::RendererRecent};
use serde_json::Value;
use std::{
    env,
    io::{self, BufRead},
    path::PathBuf,
};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let workspace = PathBuf::from(
        env::args_os()
            .nth(1)
            .ok_or("synthetic fixture path required")?,
    );
    let profile = tempfile::tempdir()?;
    let path = profile.path().join("notes.sqlite");
    let mut writer = Store::open(&path)?;
    let report = writer.import_workspace(&workspace)?;
    #[cfg(target_os = "linux")]
    for book in report.books {
        let history = writer.history_source(book)?.read(&workspace, "", "")?;
        writer.import_native_history(history)?;
    }
    drop(writer);
    let reader = Store::read_only(&path)?;
    for input in io::stdin().lock().lines() {
        let (op, args): (String, Value) = serde_json::from_str(&input?)?;
        let state = RendererRecent::new(profile.path())?;
        let result = state
            .handle(&reader, &op, &args)
            .ok_or("unknown operation")??;
        println!("{result}");
    }
    Ok(())
}
