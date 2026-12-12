use obobsang::Store;
use std::{fs, path::Path};
fn scan(dir: &Path, files: &mut Vec<String>) -> std::io::Result<()> {
    for ent in fs::read_dir(dir)? {
        let ent = ent?;
        if ent.file_type()?.is_dir() {
            scan(&ent.path(), files)?
        } else if ent.file_type()?.is_file() && ent.path().extension().is_some_and(|e| e == "sy") {
            files.push(fs::read_to_string(ent.path())?);
        }
    }
    Ok(())
}
fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut count = 0;
    for dir in std::env::args().skip(1) {
        let mut files = Vec::new();
        scan(Path::new(&dir), &mut files)?;
        let mut s = Store::open(":memory:")?;
        for raw in files {
            let id = s.import(1, vec![raw.clone()])?[0];
            assert_eq!(s.original(id)?, raw);
            assert!(s.get(id)?.imported);
            count += 1;
        }
    }
    assert!(count > 0);
    println!("verified {count} original documents");
    Ok(())
}
