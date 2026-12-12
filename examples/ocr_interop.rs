//! Run via python3 tests/ocr_compat.py. The Go kernel supplies the seed cache
//! and verifies the snapshot and each subsequent Rust export independently.
use obobsang::Store;
use serde_json::{Value, json};
use std::{error::Error, fs, path::PathBuf};

const BOOK: &str = "20261001020001-aaaaaaa";
const SECOND: &str = "20261001020002-bbbbbbb";
const CACHE: &str = "assets/ocr-texts.json";
const FILE: &str = "assets/file.png";
const LOCAL: &str = "识别文本：笔记本\n第二行 🌱";
const GLOBAL: &str = "识别文本：全局";

fn image(db: &Store, book: i64) -> (i64, i64) {
    let note = db.tree(book).unwrap()[0].id;
    let asset = db
        .assets(note)
        .unwrap()
        .into_iter()
        .find(|asset| asset.path == FILE)
        .unwrap();
    (note, asset.id)
}

fn main() -> Result<(), Box<dyn Error>> {
    let output = PathBuf::from(
        std::env::args_os()
            .nth(1)
            .ok_or("expected Go fixture directory")?,
    );
    let temp = tempfile::tempdir_in(&output)?;
    let data = temp.path().join("data");
    let seed = fs::read(output.join("seed").join(CACHE))?;
    fs::create_dir_all(data.join("assets"))?;
    fs::write(data.join(CACHE), &seed)?;
    fs::write(data.join(FILE), b"png-global")?;
    fs::create_dir_all(data.join(BOOK).join("assets"))?;
    fs::write(data.join(BOOK).join(FILE), b"png-local")?;

    let mut originals = vec![CACHE.to_owned(), FILE.to_owned(), format!("{BOOK}/{FILE}")];
    for (i, book) in [BOOK, SECOND].iter().enumerate() {
        let dir = data.join(book);
        let id = format!("2026100102010{i}-doc0001");
        let paragraph = format!("2026100102020{i}-par0001");
        fs::create_dir_all(dir.join(".siyuan"))?;
        fs::write(
            dir.join(".siyuan/conf.json"),
            json!({"name":book}).to_string(),
        )?;
        let doc = json!({
            "Type":"NodeDocument","ID":id,"Spec":"2","Properties":{"id":id,"title":book},
            "Children":[{"Type":"NodeParagraph","ID":paragraph,"Properties":{"id":paragraph},
                "Children":[{"Type":"NodeImage","Children":[
                    {"Type":"NodeLinkDest","Data":"assets/file.png?width=100#preview"}
                ]}]
            }]
        });
        fs::write(dir.join(format!("{id}.sy")), doc.to_string())?;
        originals.push(format!("{book}/{id}.sy"));
        originals.push(format!("{book}/.siyuan/conf.json"));
    }

    let mut db = Store::open(":memory:")?;
    let books = db.import_workspace(temp.path())?.books;
    assert_eq!(books.len(), 2);
    let (note, asset) = image(&db, books[0]);
    let (second, global) = image(&db, books[1]);
    assert_eq!(db.asset_bytes(asset)?, b"png-local");
    assert_eq!(db.asset_bytes(global)?, b"png-global");
    assert!(db.ocr_get(note, global).is_err());
    assert!(db.ocr_get(second, asset).is_err());
    let info = db.ocr_get(note, asset)?;
    assert_eq!(info.text, "旧版笔记本");
    assert_eq!(db.ocr_get(second, global)?.text, "全局原文");
    db.ocr_save(note, asset, &info.version, LOCAL)?;
    assert_eq!(db.ocr_get(note, asset)?.text, LOCAL);
    let shared = db.ocr_get(second, global)?;
    assert_eq!(shared.text, "全局原文");
    db.export_current(books[0], &output.join("local"))?;

    db.ocr_save(second, global, &shared.version, GLOBAL)?;
    assert_eq!(db.ocr_get(second, global)?.text, GLOBAL);
    assert_eq!(db.ocr_get(note, asset)?.text, LOCAL);
    db.export_current(books[1], &output.join("current"))?;
    db.export_snapshot(books[0], &output.join("snapshot"))?;
    assert_eq!(fs::read(data.join(CACHE))?, seed);
    for file in originals {
        assert_eq!(
            fs::read(output.join("snapshot").join(&file))?,
            fs::read(data.join(&file))?,
            "{file}"
        );
    }
    // Inspect the actual legacy entry too. GetAssetText prefers a canonical
    // key and would otherwise mask a stale value under the exact old URL.
    let mut expected: Value = serde_json::from_slice(&seed)?;
    expected[format!("{FILE}?width=100&box={BOOK}")] = json!(LOCAL);
    expected[format!("{FILE}?box={BOOK}")] = json!(LOCAL);
    for stage in ["local", "current"] {
        if stage == "current" {
            expected[FILE] = json!(GLOBAL);
        }
        let exported: Value = serde_json::from_slice(&fs::read(output.join(stage).join(CACHE))?)?;
        assert_eq!(exported, expected);
    }
    let mut reopened = Store::open(":memory:")?;
    let books = reopened.import_workspace(&output.join("current"))?.books;
    for (book, text) in [(books[0], LOCAL), (books[1], GLOBAL)] {
        let (note, asset) = image(&reopened, book);
        assert_eq!(reopened.ocr_get(note, asset)?.text, text);
    }
    Ok(())
}
