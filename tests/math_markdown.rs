use obobsang::{Store, md_import::TextFile, preview};
use serde_json::{Value, json};

fn import(source: &str) -> (Value, String) {
    let db = Store::open(":memory:").unwrap();
    let id = db
        .import_text(
            1,
            vec![TextFile {
                name: "数学.md".into(),
                content: source.into(),
            }],
        )
        .unwrap()[0];
    let root = db.document(id, 2).unwrap();
    let md = db.markdown(id).unwrap();
    assert_eq!(db.document(id, 2).unwrap(), root);
    (root, md)
}

fn formulas(source: &str) -> Vec<Value> {
    preview::parse(source)
        .unwrap()
        .as_array()
        .unwrap()
        .iter()
        .filter(|v| v[0] == "math")
        .cloned()
        .collect()
}

#[test]
fn equations_share_raw_preview_and_round_trip_to_native_blocks() {
    let inline = r#"0 < x < 1 \quad y > 0 \quad \text{A \& B "quoted" \$5}"#;
    let display = r#"\begin{pmatrix}
a & \frac{b}{c} \\
x < y & z > 0
\end{pmatrix}"#;
    let source = format!("行内公式 ${inline}$。\n\n$$\n{display}\n$$");
    let (root, md) = import(&source);
    let blocks = &root["Children"];
    let mark = &blocks[0]["Children"][1];
    assert_eq!(
        mark,
        &json!({"Type":"NodeTextMark","TextMarkType":"inline-math",
        "TextMarkInlineMathContent":r#"0 &lt; x &lt; 1 \quad y &gt; 0 \quad \text{A \&amp; B &quot;quoted&quot; \$5}"#})
    );
    assert_eq!(blocks[1]["Type"], "NodeMathBlock");
    let parts = &blocks[1]["Children"];
    assert_eq!(parts[0], json!({"Type":"NodeMathBlockOpenMarker"}));
    assert_eq!(parts[1]["Type"], "NodeMathBlockContent");
    assert_eq!(parts[1]["Data"], display);
    assert!(parts[1].get("ID").is_none());
    assert!(parts[1].get("Properties").is_none());
    assert!(blocks[1]["ID"].is_string());
    assert_eq!(blocks[1]["ID"], blocks[1]["Properties"]["id"]);
    assert_eq!(parts[2], json!({"Type":"NodeMathBlockCloseMarker"}));
    let expected = [
        json!(["math", inline, false]),
        json!(["math", display, true]),
    ];
    assert_eq!(formulas(&source), expected);
    assert_eq!(formulas(&md), expected);
    assert!(md.ends_with(&source), "{md}");
    let (again, _) = import(&md);
    assert_eq!(again["Children"][1]["Children"][1], *mark);
    assert_eq!(again["Children"][2]["Children"][1]["Data"], display);
}

#[test]
fn standalone_fences_keep_markdown_inside_latex_inert() {
    let body = "a &= b \\\\\n+ c\n\n- d\n> e\n# heading\n  \\text{price: \\$1}";
    let source = format!("前文\n$$\n{body}\n$$\n后文\n$$E=mc^2$$");
    let (root, md) = import(&source);
    let blocks = &root["Children"];
    assert_eq!(blocks[0]["Type"], "NodeParagraph");
    assert_eq!(blocks[1]["Children"][1]["Data"], body);
    assert_eq!(blocks[2]["Type"], "NodeParagraph");
    assert_eq!(blocks[3]["Children"][1]["Data"], "E=mc^2");
    let expected = [json!(["math", body, true]), json!(["math", "E=mc^2", true])];
    assert_eq!(formulas(&source.replace('\n', "\r\n")), expected);
    assert_eq!(formulas(&md), expected);
}

#[test]
fn code_currency_and_escaped_markers_remain_literal() {
    let source = r#"Price $10 and $20.00, $5-$10，$5到$10，\$not-math\$，`$code$`，$2+2=4$。

```tex
$$
x^2
$$
$raw$
```"#;
    let (doc, md) = import(source);
    let expected = [json!(["math", "2+2=4", false])];
    assert_eq!(formulas(source), expected);
    assert_eq!(formulas(&md), expected);
    assert_eq!(doc["Children"][1]["Type"], "NodeCodeBlock");
    assert_eq!(
        doc["Children"][1]["Children"][2]["Data"],
        "$$\nx^2\n$$\n$raw$\n"
    );
    let visible = preview::parse(&md)
        .unwrap()
        .as_array()
        .unwrap()
        .iter()
        .filter(|v| v[0] == "text")
        .filter_map(|v| v[1].as_str())
        .collect::<String>();
    assert!(
        visible.contains("Price $10 and $20.00, $5-$10，$5到$10，$not-math$"),
        "{visible}"
    );
}

#[test]
fn math_combines_with_styles_links_quotes_and_table_cells() {
    let source = r#"**$x^2$** [$a_1$](https://example.org) and $x$$y$

> $$
> \alpha + \beta
> $$

| A |
| --- |
| $a\|b$ |"#;
    let (root, md) = import(source);
    let marks = &root["Children"][0]["Children"];
    assert_eq!(marks[0]["TextMarkType"], "strong inline-math");
    assert_eq!(marks[2]["TextMarkAHref"], "https://example.org");
    assert_eq!(root["Children"][1]["Children"][1]["Type"], "NodeMathBlock");
    let expected = [
        json!(["math", "x^2", false]),
        json!(["math", "a_1", false]),
        json!(["math", "x", false]),
        json!(["math", "y", false]),
        json!(["math", r#"\alpha + \beta"#, true]),
        json!(["math", "a|b", false]),
    ];
    assert_eq!(formulas(source), expected);
    assert_eq!(formulas(&md), expected, "{md}");
}

#[test]
fn marks_are_encoded_once_and_raw_nodes_stay_literal() {
    let source = r#"A < B & C `x < y && "q" &lt;` **A & B** $x &lt; y$"#;
    let (doc, md) = import(source);
    let nodes = doc["Children"][0]["Children"].as_array().unwrap();
    let literal = nodes
        .iter()
        .filter_map(|v| v["Data"].as_str())
        .collect::<String>();
    assert!(literal.starts_with("A < B & C "));
    let code = nodes.iter().find(|n| n["TextMarkType"] == "code").unwrap();
    assert_eq!(
        code["TextMarkTextContent"],
        "x &lt; y &amp;&amp; &quot;q&quot; &amp;lt;"
    );
    assert!(md.contains(r#"`x < y && "q" &lt;` **A &amp; B**"#), "{md}");
    assert_eq!(formulas(&md), [json!(["math", "x &lt; y", false])]);
}

#[test]
fn kernel_import_and_editor_variants_export_the_same_latex() {
    for raw in [
        include_str!("fixtures/math-editor.sy"),
        include_str!("fixtures/math-import.sy"),
    ] {
        let mut store = Store::open(":memory:").unwrap();
        let id = store.import(1, vec![raw.into()]).unwrap()[0];
        let md = store.markdown(id).unwrap();
        let events = formulas(&md);
        assert_eq!(
            events[0],
            json!([
                "math",
                r#"0 < x < 1 \quad y > 0 \quad \text{A \& B}"#,
                false
            ])
        );
        assert_eq!(
            events[1],
            json!([
                "math",
                "\\begin{pmatrix}\na & \\frac{b}{c} \\\\\nx < y & z > 0\n\\end{pmatrix}",
                true
            ])
        );
        let (_, again) = import(&md);
        assert_eq!(formulas(&again), events);
    }
}
