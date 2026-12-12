//! Disposable line-JSON test bridge, used only by tests/renderer_styles_native.py.
use obobsang::{Error, Result, renderer_styles::RendererStyles};
use serde_json::Value;
use std::{
    io::{self, BufRead, Write},
    path::Path,
};

fn main() -> Result<()> {
    let input = Path::new("synthetic-renderer-styles");
    if !input.is_file() {
        return Err(Error::Invalid("synthetic fixture required"));
    }
    let api = RendererStyles::new(Path::new("profile"))?;
    if std::env::args().nth(1).as_deref() == Some("--import") {
        api.import_data(Path::new("copy/data"))?;
    }
    for line in io::stdin().lock().lines() {
        let req: Value = serde_json::from_str(&line?).map_err(|_| Error::Invalid("bad request"))?;
        let value = api
            .handle(req["path"].as_str().unwrap_or_default(), &req["args"])
            .ok_or(Error::Invalid("missing test endpoint"))??;
        println!("{value}");
        io::stdout().flush()?;
    }
    Ok(())
}
