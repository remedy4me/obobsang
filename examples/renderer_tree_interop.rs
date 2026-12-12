//! Harness for tests/renderer_tree_compat.py. Uses a throwaway, in-memory DB.
use obobsang::Store;
use serde_json::Value;
use std::{
    env,
    io::{self, BufRead},
    path::PathBuf,
};

fn main() {
    let [source, output]: [PathBuf; 2] = env::args_os()
        .skip(1)
        .map(PathBuf::from)
        .collect::<Vec<_>>()
        .try_into()
        .unwrap();
    let mut db = Store::open(":memory:").unwrap();
    db.renderer_prepare().unwrap();
    let report = db.import_workspace(&source).unwrap();
    for line in io::stdin().lock().lines() {
        let (route, body): (String, Value) = serde_json::from_str(&line.unwrap()).unwrap();
        let result = db
            .renderer_tree(&format!("/api/{route}"), &body, true)
            .unwrap();
        println!("{result}");
    }
    db.export_current(report.books[0], &output).unwrap();
}
