//! Compare existing relation edits against the snapshots in av_relation_compat.py.
use obobsang::Store;
use serde::Deserialize;
use serde_json::{Value, json};
use std::{
    fs,
    path::{Path, PathBuf},
};
const BOOKS: &str = "storage/av/20240208155918-uylgwbj.json";
const AUTHORS: &str = "storage/av/20240208155809-en6nazm.json";
const WORKS: &str = "20240208160305-zpea2hv";
const WRITERS: &str = "20240208160313-c1j9gn3";
const ROLLUP: &str = "20240208161647-9kouyoq";
const LIU: &str = "20240208155900-dsz2mbr";
const THIRD: &str = "20240208161625-9lg8l80";
type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;

#[derive(Deserialize)]
struct Config {
    queries: Vec<(String, usize)>,
    steps: Vec<(String, Vec<String>)>,
    one_way: Vec<String>,
}

struct Pair {
    db: Store,
    book: i64,
    authors: i64,
    books: i64,
}

impl Pair {
    fn open(path: &Path) -> Result<Self> {
        let mut db = Store::open(":memory:")?;
        let book = db.import_workspace(path)?.books[0];
        let resources = db.resources(book)?;
        let resource = |suffix: &str| {
            resources
                .iter()
                .find(|r| r.path.ends_with(suffix))
                .map(|r| r.id)
        };
        Ok(Self {
            db,
            book,
            authors: resource(AUTHORS).ok_or("missing Authors")?,
            books: resource(BOOKS).ok_or("missing Books")?,
        })
    }

    fn revisions(&self) -> Result<(i64, i64)> {
        Ok((
            self.db.table(self.authors)?.revision,
            self.db.table(self.books)?.revision,
        ))
    }

    fn state(&self, config: &Config) -> Result<Value> {
        let (source, target) = self.revisions()?;
        let mut data = json!({"forward":{},"reverse":{},"counts":{},"candidates":[]});
        for (file, field, key, other) in [
            (self.authors, WORKS, "forward", target),
            (self.books, WRITERS, "reverse", source),
        ] {
            let table = self.db.table(file)?;
            for row in table.rows {
                let response =
                    self.db
                        .relation_candidates(file, table.revision, field, &row.id, "", 1)?;
                assert_eq!(response.target_revision, other);
                data[key][&row.id] = json!(
                    response
                        .selected
                        .iter()
                        .map(|item| &item.id)
                        .collect::<Vec<_>>()
                );
                if file == self.authors {
                    let col = table
                        .columns
                        .iter()
                        .position(|c| c.id == ROLLUP)
                        .ok_or("missing rollup")?;
                    data["counts"][&row.id] = json!(row.cells[col].text);
                }
            }
        }
        data["candidates"] = self.candidates(config)?;
        Ok(data)
    }

    fn candidates(&self, config: &Config) -> Result<Value> {
        let (source, target) = self.revisions()?;
        let mut candidates = Vec::new();
        for (term, page) in &config.queries {
            let response =
                self.db
                    .relation_candidates(self.authors, source, WORKS, LIU, term, *page)?;
            assert_eq!(response.target_revision, target);
            let mut value = serde_json::to_value(response)?;
            value
                .as_object_mut()
                .ok_or("not an object")?
                .remove("target_revision");
            candidates.push(value);
        }
        Ok(Value::Array(candidates))
    }

    fn change(&self, items: &[String], expected: (i64, i64)) -> Result<()> {
        let (source, target) = self.revisions()?;
        self.db
            .set_table_relation(self.authors, source, WORKS, LIU, target, items.to_vec())?;
        assert_eq!(
            self.revisions()?,
            (source + expected.0, target + expected.1)
        );
        Ok(())
    }

    fn reject_bad_edits(&self, selected: &[String]) -> Result<()> {
        let (source, target) = self.revisions()?;
        let with = |id: &str| {
            let mut updated = selected.to_vec();
            updated.push(id.to_string());
            updated
        };
        for (s, t, items) in [
            (source - 1, target, vec![]),
            (source, target - 1, vec![]),
            (source, target, with(THIRD)),
            (source, target, with("20261031000000-missing")),
            (source, target, with(&selected[0])),
        ] {
            assert!(
                self.db
                    .set_table_relation(self.authors, s, WORKS, LIU, t, items)
                    .is_err()
            );
            assert_eq!(self.revisions()?, (source, target));
        }
        Ok(())
    }
}

fn main() -> Result<()> {
    let mut args = std::env::args_os().skip(1);
    let input = PathBuf::from(args.next().ok_or("missing native snapshots")?);
    let output = PathBuf::from(args.next().ok_or("missing export directory")?);
    let config: Config = serde_json::from_slice(&fs::read(input.join("config.json"))?)?;
    let pair = Pair::open(&input.join("initial"))?;
    let mut report = json!({"native":{"initial":pair.state(&config)?},"rust":{}});
    for (name, items) in &config.steps {
        report["native"][name] = Pair::open(&input.join(name))?.state(&config)?;
        let reverse_change = i64::from(name != "reordered");
        pair.change(items, (1, reverse_change))?;
        pair.change(items, (0, 0))?;
        if name == "reordered" {
            pair.reject_bad_edits(items)?;
        }
        report["rust"][name] = pair.state(&config)?;
        pair.db.export_current(pair.book, &output.join(name))?;
    }
    let one = Pair::open(&input.join("one_way"))?;
    one.change(&config.one_way, (1, 0))?;
    one.change(&config.one_way, (0, 0))?;
    report["one_way"] = one.candidates(&config)?;
    one.db.export_current(one.book, &output.join("one_way"))?;
    println!("{report}");
    Ok(())
}
