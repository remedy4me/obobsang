//! Export fresh SiYuan workspaces for tests/rich_compat.py.
//! cargo run --locked --no-default-features --example rich_interop -- "$out"
//! python3 tests/rich_compat.py --against-fixtures "$out"/body/*/*.sy
//! python3 tests/rich_compat.py --edited-title "$out"/title/*/*-title01.sy
use obobsang::{Store, blocks::Edit, rich_title, title_edit::TitleEdit};
use serde_json::Value;
use std::{error::Error, fs, path::PathBuf};

const TITLE: &str = include_str!("../tests/fixtures/rich-title.sy");
const TABLE: &str = include_str!("../tests/fixtures/rich-table.sy");
const BODY: &str = "Rust 编辑了独立正文 🌱";

fn main() -> Result<(), Box<dyn Error>> {
    let output = PathBuf::from(
        std::env::args_os()
            .nth(1)
            .ok_or("expected an output directory")?,
    );
    fs::create_dir_all(&output)?;
    let mut db = Store::open(":memory:")?;
    let ids = db.import(1, vec![TITLE.into(), TABLE.into()])?;
    assert_eq!(db.get(ids[0])?.title, "计划 A/B & 预算x+y注正文");
    for (&id, source) in ids.iter().zip([TITLE, TABLE]) {
        let before: Value = serde_json::from_str(source)?;
        let revision = db.edit(
            id,
            1,
            vec![Edit::Text {
                path: vec![0, 0],
                text: BODY.into(),
            }],
        )?;
        let after = db.document(id, revision)?;
        assert_eq!(after["Children"][0]["Children"][0]["Data"], BODY);
        assert_eq!(after["DocumentTitle"], before["DocumentTitle"]);
        assert_eq!(after["Children"][1], before["Children"][1]);
        assert_eq!(db.original(id)?, source);
    }
    db.export_current(1, &output.join("body"))?;
    let id = ids[0];
    let revision = db.get(id)?.revision;
    let before = db.document(id, revision)?;
    let revision = db.edit_title(
        id,
        revision,
        vec![
            TitleEdit {
                index: Some(1),
                text: r#"结算 <A> & "B" 🌱"#.into(),
                styles: vec!["mark".into(), "u".into()],
            },
            TitleEdit {
                index: None,
                text: " / 完成".into(),
                styles: vec![],
            },
        ],
    )?;
    let after = db.document(id, revision)?;
    let original = rich_title::read(&before)?.unwrap();
    let edited = rich_title::read(&after)?.unwrap();
    assert_eq!(
        edited.text,
        r#"计划 A/B & 结算 <A> & "B" 🌱x+y注正文 / 完成"#
    );
    assert_eq!(edited.text, db.get(id)?.title);
    assert_eq!(edited.nodes[1]["TextMarkType"], "mark u");
    assert_eq!(edited.nodes[0], original.nodes[0]);
    // The original math, private memo and static block reference stay intact.
    assert_eq!(edited.nodes[2..5], original.nodes[2..]);
    assert_eq!(after["Children"], before["Children"]);
    assert_eq!(db.original(id)?, TITLE);
    db.export_current(1, &output.join("title"))?;
    Ok(())
}
