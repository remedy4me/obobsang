//! Feed one original /api/av request or /api/transactions batch per line.
//! The native comparison supplies temporary paths and controls every request.
use obobsang::Store;
use serde_json::Value;
use std::{
    env,
    io::{self, BufRead},
    path::PathBuf,
};
fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut args = env::args_os().skip(1);
    let input = PathBuf::from(args.next().ok_or("source")?).canonicalize()?;
    let export = PathBuf::from(args.next().ok_or("empty export")?);
    let mut db = Store::open(":memory:")?;
    let book = db.import_workspace(&input)?.books[0];
    let mut current = None;
    for line in io::stdin().lock().lines() {
        let request: Value = serde_json::from_str(&line?)?;
        let path = request["path"].as_str().ok_or("path")?;
        let body = &request["body"];
        let response = match path {
            "/api/av/renderAttributeView" => {
                let (data, version) = db.renderer_av_render(body)?;
                current = Some((body["id"].as_str().ok_or("id")?.to_string(), version));
                data
            }
            "/api/transactions" => {
                let (id, version) = current.as_mut().ok_or("read first")?;
                let (data, next) = db.renderer_av_transactions_for(id, body, *version)?;
                *version = next;
                data
            }
            "/api/av/getAttributeViewRowSort"
            | "/api/av/getAttributeViewAddingBlockDefaultValues" => db.api(path, body),
            _ => return Err("unsupported route".into()),
        };
        println!("{response}");
    }
    db.export_current(book, &export)?;
    Ok(())
}
