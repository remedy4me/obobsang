//! JSON projection only. Does not apply a theme or execute scripts.
fn main() -> Result<(), Box<dyn std::error::Error>> {
    for path in std::env::args_os().skip(1) {
        let theme = obobsang::plugins::themes::inspect(std::path::Path::new(&path))?;
        println!("{}", serde_json::to_string(&theme)?);
    }
    Ok(())
}
