//! Read-only test harness for the host-independent desktop IPC adapter.
//! Preferences are written only inside a disposable test profile.
use obobsang::renderer_config::RendererConfig;
use serde_json::Value;
use std::io::{self, BufRead};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let profile = tempfile::tempdir()?;
    for line in io::stdin().lock().lines() {
        let (path, args): (String, Value) = serde_json::from_str(&line?)?;
        let config = RendererConfig::new(profile.path())?;
        let result = config.handle(&path, &args).ok_or("unknown route")??;
        println!("{result}");
    }
    Ok(())
}
