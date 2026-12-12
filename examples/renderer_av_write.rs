//! Drive the original renderer's native transactions in an isolated imported copy.
use obobsang::Store;
use serde_json::{Value, json};
use std::{env, io, path::PathBuf};
fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut args = env::args_os().skip(1);
    let source = PathBuf::from(args.next().ok_or("source")?);
    let out = PathBuf::from(args.next().ok_or("empty output")?);
    let mut db = Store::open(":memory:")?;
    let report = db.import_workspace(&source.canonicalize()?)?;
    let book = report.books[0];
    let input: Value = serde_json::from_reader(io::stdin())?;
    let read = &input["read"];
    let (_, mut revision) = db.renderer_av_render(read)?;
    let mut output = vec![];
    for (index, body) in input["batches"]
        .as_array()
        .ok_or("batches")?
        .iter()
        .enumerate()
    {
        eprintln!(
            "{} {}",
            index, body["transactions"][0]["doOperations"][0]["action"]
        );
        let (response, next) =
            db.renderer_av_transactions_for(read["id"].as_str().ok_or("id")?, body, revision)?;
        let (render, version) = db.renderer_av_render(read)?;
        assert_eq!(version, next);
        revision = next;
        output.push(json!({"response":response,"render":render}));
        if input["snapshots"]
            .as_array()
            .is_some_and(|s| s.contains(&json!(index)))
        {
            db.export_current(book, &out.join(index.to_string()))?;
        }
    }
    serde_json::to_writer(io::stdout(), &output)?;
    Ok(())
}
