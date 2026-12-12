//! cargo run --locked --no-default-features --example math_interop -- "$out"
//! python3 tests/math_compat.py --stage formatted "$out"/formatted/*/*.sy
//! python3 tests/math_compat.py --stage edited "$out"/edited/*/*.sy
use obobsang::{Store, blocks::Edit, math_edit::MathEdit};
use std::{error::Error, fs, path::PathBuf};

const SOURCES: [&str; 2] = [
    include_str!("../tests/fixtures/math-editor.sy"),
    include_str!("../tests/fixtures/math-import.sy"),
];

fn math(edit: MathEdit) -> Edit {
    Edit::Math { edit }
}

fn main() -> Result<(), Box<dyn Error>> {
    let output = PathBuf::from(
        std::env::args_os()
            .nth(1)
            .ok_or("expected an output directory")?,
    );
    fs::create_dir_all(&output)?;
    let mut db = Store::open(":memory:")?;
    let ids = db.import(1, SOURCES.map(str::to_owned).into())?;
    assert_eq!(ids.len(), SOURCES.len());
    for &id in &ids {
        let before = db.document(id, 1)?;
        let revision = db.edit(
            id,
            1,
            vec![Edit::FormatRange {
                parent: vec![0],
                first: 0,
                start: 0,
                last: 2,
                end: 1,
                style: "u".into(),
            }],
        )?;
        let after = db.document(id, revision)?;
        // Formatting through the comma after the bold text splits that leaf.
        // Both forms of the original inline source must survive verbatim.
        assert_eq!(
            after["Children"][0]["Children"][4],
            before["Children"][0]["Children"][3]
        );
        assert_eq!(after["Children"][1], before["Children"][1]);
    }
    db.export_current(1, &output.join("formatted"))?;

    for (&id, source) in ids.iter().zip(SOURCES) {
        let revision = db.get(id)?.revision;
        db.edit(
            id,
            revision,
            vec![
                math(MathEdit::Replace {
                    path: vec![0, 4],
                    source: r#"0 < t < 2 \quad y > x \quad \text{"A" \& B}"#.into(),
                }),
                math(MathEdit::Replace {
                    path: vec![1, 1],
                    source: r"\begin{aligned}
x &< \frac{1}{2} \\
y &> 0
\end{aligned}"
                        .into(),
                }),
                Edit::Text {
                    path: vec![0, 5],
                    text: "。🌱x < y。".into(),
                },
                // The period and emoji occupy three UTF-16 code units.
                math(MathEdit::Convert {
                    path: vec![0, 5],
                    start: 3,
                    end: 8,
                }),
                math(MathEdit::Append {
                    index: 0,
                    source: r"\frac{a}{b}".into(),
                }),
                math(MathEdit::Create {
                    index: 2,
                    source: r"\begin{bmatrix}1 & 2 \\ 3 & 4\end{bmatrix}".into(),
                }),
            ],
        )?;
        assert_eq!(db.original(id)?, source);
    }
    db.export_current(1, &output.join("edited"))?;
    Ok(())
}
