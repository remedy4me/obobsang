use crate::math::Formula;
use quick_xml::{Reader, events::Event};

// Rebuild only presentation elements. Ignore all converter-supplied CSS
// and attributes, and reject namespaces, HTML integration points and DTDs.
fn clean(xml: &str, display: bool) -> Option<String> {
    let mut reader = Reader::from_str(xml);
    let mut output = String::new();
    let mut depth = 0;
    let mut count = 0;
    loop {
        let event = reader.read_event().ok()?;
        count += 1;
        if count > 8192 || depth > 64 {
            return None;
        }
        match event {
            Event::Start(ref e) | Event::Empty(ref e) => {
                let name = e.name();
                let tag = name.as_ref();
                if depth == 0 {
                    if tag != "math" || !output.is_empty() {
                        return None;
                    }
                    output.push_str(if display {
                        "<math display=\"block\">"
                    } else {
                        "<math display=\"inline\">"
                    });
                } else if matches!(
                    tag,
                    "mrow"
                        | "mi"
                        | "mn"
                        | "mo"
                        | "mtext"
                        | "ms"
                        | "mspace"
                        | "mfrac"
                        | "msqrt"
                        | "mroot"
                        | "msub"
                        | "msup"
                        | "msubsup"
                        | "munder"
                        | "mover"
                        | "munderover"
                        | "mmultiscripts"
                        | "mprescripts"
                        | "none"
                        | "mtable"
                        | "mtr"
                        | "mtd"
                        | "mpadded"
                        | "mphantom"
                        | "mstyle"
                        | "menclose"
                ) {
                    output.push_str(&format!("<{tag}>"));
                } else {
                    return None;
                }
                if matches!(event, Event::Empty(_)) {
                    output.push_str(&format!("</{tag}>"))
                } else {
                    depth += 1
                }
            }
            Event::End(e) if depth > 0 => {
                // Reader verifies that each close name matches its approved open.
                depth -= 1;
                output.push_str(&format!("</{}>", e.name().as_ref()));
            }
            Event::Text(e) if depth > 0 => output.push_str(&super::escape(e.as_ref())),
            Event::GeneralRef(e) if depth > 0 => {
                let raw = e.as_ref();
                let entity = quick_xml::escape::resolve_predefined_entity(raw)
                    .map(str::to_owned)
                    .or_else(|| e.resolve_char_ref().ok().flatten().map(|ch| ch.to_string()))?;
                output.push_str(&super::escape(&entity));
            }
            Event::Eof if depth == 0 && !output.is_empty() => return Some(output),
            _ => return None,
        }
    }
}
pub(super) fn render(items: &[Formula]) -> Vec<Option<String>> {
    let mut result = vec![];
    for chunk in items.chunks(32).take(8) {
        let mut budget = 64 << 10;
        let input = chunk
            .iter()
            .map(|item| {
                if item.source.len() > budget || item.source.len() > 32 << 10 {
                    Formula {
                        source: String::new(),
                        display: item.display,
                    }
                } else {
                    budget -= item.source.len();
                    item.clone()
                }
            })
            .collect();
        let Ok(outputs) = crate::math::render(input) else {
            break;
        };
        if outputs.len() != chunk.len() {
            break;
        }
        result.extend(
            chunk
                .iter()
                .zip(outputs)
                .map(|(item, value)| value.and_then(|xml| clean(&xml, item.display))),
        );
    }
    result
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn rebuilds_only_presentation() {
        let value=clean(r#"<math><mrow style="url(file:)"><mi onclick="x">a</mi><mo>&lt;</mo><mi>b</mi></mrow></math>"#,true).unwrap();
        assert_eq!(
            value,
            "<math display=\"block\"><mrow><mi>a</mi><mo>&lt;</mo><mi>b</mi></mrow></math>"
        );
        for xml in [
            "<math><script/></math>",
            "<math><annotation-xml/></math>",
            "<math><mi></style></math>",
            "<!DOCTYPE math><math/>",
            "<math></math><math/>",
        ] {
            assert!(clean(xml, false).is_none());
        }
    }
}
