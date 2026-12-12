//! Print one inspection result per path. Does not persist or run any code.
use obobsang::{Store, plugins::Package};
use serde_json::json;
use std::path::Path;

fn main() {
    let db = Store::open(":memory:").unwrap();
    for arg in std::env::args_os().skip(1) {
        match Package::open(Path::new(&arg)).and_then(|p| db.inspect_plugin_package(p)) {
            Ok(package) => println!("{}", json!(package)),
            Err(err) => println!("{}", json!({"error":err.to_string()})),
        }
    }
}
