pub use crate::api::fulltext::Sessions;
use crate::{Error, Result, Store};
use rusqlite::{OptionalExtension, params};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::HashSet;

#[derive(Debug, Deserialize, Serialize)]
pub struct Cursor {
    pub note: i64,
    pub index: usize,
}

#[derive(Debug, Serialize)]
pub struct SearchPage {
    pub hits: Vec<Hit>,
    pub next: Option<Cursor>,
}

#[derive(Debug, Serialize)]
pub struct Hit {
    pub id: i64,
    pub title: String,
    pub book: String,
    pub block: String,
    pub kind: String,
    pub before: String,
    pub matched: String,
    pub after: String,
    pub previous: String,
    pub following: String,
}

struct Block<'a> {
    id: &'a str,
    kind: &'a str,
    text: String,
    tagged: bool,
}

const TYPES: &[&str] = &[
    "NodeDocument",
    "NodeHeading",
    "NodeParagraph",
    "NodeCodeBlock",
    "NodeMathBlock",
    "NodeTable",
    "NodeHTMLBlock",
];

fn collect<'a>(node: &'a Value, ancestor: &'a str, tag: &str, out: &mut Vec<Block<'a>>) {
    let kind = node["Type"].as_str().unwrap_or("");
    let id = node["ID"]
        .as_str()
        .filter(|id| !id.is_empty())
        .unwrap_or(ancestor);
    if TYPES[1..].contains(&kind) {
        let mut b = Block {
            id,
            kind,
            text: String::new(),
            tagged: false,
        };
        inline(node, tag, &mut b);
        out.push(b);
    } else if let Some(children) = node["Children"].as_array() {
        for child in children {
            collect(child, id, tag, out)
        }
    }
}

fn inline(node: &Value, tag: &str, b: &mut Block<'_>) {
    let kind = node["Type"].as_str().unwrap_or("");
    match kind {
        "NodeTextMark" => {
            let text = crate::siyuan::mark_text(node);
            b.text.push_str(&text);
            if !tag.is_empty()
                && node["TextMarkType"]
                    .as_str()
                    .is_some_and(|types| types.split_whitespace().any(|t| t == "tag"))
            {
                let label = text.to_ascii_lowercase();
                b.tagged |= label == tag
                    || label
                        .strip_prefix(tag)
                        .is_some_and(|suffix| suffix.starts_with('/'));
            }
        }
        "NodeSoftBreak" | "NodeHardBreak" | "NodeBr" => b.text.push('\n'),
        kind if kind.ends_with("Marker")
            || matches!(kind, "NodeKramdownSpanIAL" | "NodeKramdownBlockIAL") =>
        {
            return;
        }
        // Lute's Data on structural nodes is the HTML tag name. Image
        // alt text belongs to the paragraph, not the OCR result.
        "NodeTable" | "NodeTableHead" | "NodeTableRow" | "NodeTableCell" => (),
        "NodeImage" => {
            if let Some(children) = node["Children"].as_array() {
                for alt in children.iter().filter(|c| c["Type"] == "NodeLinkText") {
                    inline(alt, tag, b);
                }
            }
            return;
        }
        _ => {
            if let Some(text) = node["Data"].as_str() {
                b.text.push_str(text)
            }
        }
    }
    if let Some(children) = node["Children"].as_array() {
        for child in children {
            inline(child, tag, b)
        }
    }
    if kind == "NodeTableCell" {
        b.text.push('\t')
    }
    if kind == "NodeTableRow" {
        b.text.push('\n')
    }
}

fn head(text: &str, n: usize) -> String {
    match text.char_indices().nth(n) {
        Some((end, _)) => format!("{}…", &text[..end]),
        None => text.to_owned(),
    }
}

fn tail(text: &str, n: usize) -> String {
    match text.char_indices().rev().nth(n) {
        Some((end, ch)) => format!("…{}", &text[end + ch.len_utf8()..]),
        None => text.to_owned(),
    }
}

fn fts_literal(text: &str) -> String {
    format!("\"{}\"", text.replace('"', "\"\""))
}

// Sort only the visible keys. Fetch a bounded snippet for one asset at a
// time, never OCR bodies in a sorter, GROUP_CONCAT, or the blocks vector.
// instr and substr both count Unicode characters. The extra character on
// each side lets head/tail distinguish complete from truncated excerpts.
const IMAGE_KEYS: &str = "SELECT asset, block FROM visible_ocr
    WHERE note=?1 ORDER BY asset, block";
const IMAGE_SNIPPET: &str = "WITH located AS MATERIALIZED (
    SELECT instr(lower(text), ?2) AS pos FROM ocr_texts WHERE asset=?1
)
SELECT substr(text,max(1,pos-49),min(49,pos-1)),
       substr(text,pos,length(?2)), substr(text,pos+length(?2),81)
FROM located,ocr_texts WHERE asset=?1 AND pos>0 AND text<>''";

impl Store {
    /// Only decode a bounded set of matching documents per request. A cursor
    /// may point inside a single long document or at the next candidate.
    pub fn search(
        &self,
        book: Option<i64>,
        query: &str,
        kind: &str,
        tag: &str,
        cursor: Option<Cursor>,
    ) -> Result<SearchPage> {
        let term = query.trim().to_ascii_lowercase();
        let tag = tag.trim().trim_matches('#').to_ascii_lowercase();
        if term.len() > 1024
            || tag.len() > 1024
            || term.contains('\0')
            || tag.contains('\0')
            || (!kind.is_empty() && kind != "NodeImage" && !TYPES.contains(&kind))
            || (term.is_empty() && tag.is_empty() && kind.is_empty())
        {
            return Err(Error::Invalid("请输入搜索词、标签或选择块类型"));
        }
        let use_term = term.chars().count() >= 3 || tag.chars().count() < 3 && !term.is_empty();
        let needle = if use_term { &term } else { &tag };
        // FTS5 trigram cannot match shorter literals. Use the same fallback
        // as the document list for one- and two-character searches.
        let (condition, needle) = if needle.chars().count() >= 3 {
            (
                "n.id IN (SELECT rowid FROM search WHERE search MATCH ?3)",
                fts_literal(needle),
            )
        } else {
            (
                "(?3='' OR instr(lower(n.title),?3)>0 OR instr(lower(n.body),?3)>0)",
                needle.clone(),
            )
        };
        let mut page = SearchPage {
            hits: Vec::new(),
            next: None,
        };
        let images = (kind.is_empty() || kind == "NodeImage") && self.prepare_ocr_search()?;
        if kind == "NodeImage" && !images {
            return Ok(page);
        }
        // OCR lives outside notes.body. Candidate asset IDs must go
        // through visible_ocr before joining the scoped/active note set.
        let mut image_queries = if images {
            Some((self.0.prepare(IMAGE_KEYS)?, self.0.prepare(IMAGE_SNIPPET)?))
        } else {
            None
        };
        let mut condition = condition.to_owned();
        // Document tags live in Properties, outside the FTS title and body.
        // Keep them as candidates when a tag was the only index predicate.
        if !use_term && !tag.is_empty() && (kind.is_empty() || kind == "NodeDocument") {
            condition = format!(
                r#"({condition} OR instr(n.structure,'"tags"') OR instr(n.structure,'\u'))"#
            );
        }
        // A tag alone must already match the owner's ordinary block, so
        // there is no need to add every note with OCR to that candidate set.
        let mut image_needle = None;
        if images && (!term.is_empty() || tag.is_empty()) {
            let (assets, literal) = if term.chars().count() >= 3 {
                (
                    "SELECT rowid FROM ocr_fts WHERE ocr_fts MATCH ?4",
                    fts_literal(&term),
                )
            } else {
                (
                    "SELECT asset FROM ocr_texts WHERE text<>'' AND (?4='' OR instr(lower(text),?4)>0)",
                    term.clone(),
                )
            };
            image_needle = Some(literal);
            let visible =
                format!("n.id IN (SELECT note FROM visible_ocr WHERE asset IN ({assets}))");
            condition = if kind == "NodeImage" {
                visible
            } else {
                format!("({condition} OR {visible})")
            };
        }
        // Unscoped pages already have an ordered index in the INTEGER PRIMARY
        // KEY. A recency index would sort full JSON rows before applying LIMIT.
        // Scoped pages use active_book. FTS still supplies rowids in either case.
        let (access, scope) = if book.is_some() {
            ("", "n.book=?1 AND")
        } else {
            ("NOT INDEXED", "")
        };
        let sql = format!(
            "SELECT n.id,n.title,b.name,n.structure,CASE WHEN n.structure IS NULL THEN n.body END
            FROM notes n {access} JOIN books b ON b.id=n.book
            WHERE n.trash=0 AND {scope} n.id<=?2 AND {condition}
            ORDER BY n.id DESC LIMIT 65"
        );
        let mut statement = self.0.prepare(&sql)?;
        let limit = cursor.as_ref().map_or(i64::MAX, |c| c.note);
        let mut rows = if let Some(image_needle) = image_needle {
            statement.query(params![book, limit, needle, image_needle])?
        } else {
            statement.query(params![book, limit, needle])?
        };
        let mut decoded = 0;
        while let Some(row) = rows.next()? {
            let id = row.get::<_, i64>(0)?;
            let start = cursor
                .as_ref()
                .filter(|c| c.note == id)
                .map_or(0, |c| c.index);
            if decoded == 64 {
                page.next = Some(Cursor { note: id, index: 0 });
                break;
            }
            decoded += 1;
            let title: String = row.get(1)?;
            let book: String = row.get(2)?;
            let root: Option<Value> = row
                .get::<_, Option<String>>(3)?
                .map(|raw| {
                    serde_json::from_str(raw.trim_start_matches('\u{feff}'))
                        .map_err(|_| Error::Invalid("文档结构无效"))
                })
                .transpose()?;
            let mut blocks = vec![Block {
                id: root.as_ref().and_then(|r| r["ID"].as_str()).unwrap_or(""),
                kind: "NodeDocument",
                text: title.clone(),
                tagged: false,
            }];
            if let Some(root) = &root {
                collect(root, blocks[0].id, &tag, &mut blocks);
                blocks[0].tagged =
                    blocks.iter().any(|b| b.tagged) || crate::tags::document_matches(root, &tag);
            } else {
                blocks.push(Block {
                    id: "",
                    kind: "NodeParagraph",
                    text: row.get(4)?,
                    tagged: false,
                });
            }
            for (index, b) in blocks.iter().enumerate().skip(start) {
                if (!kind.is_empty() && kind != b.kind)
                    || (!tag.is_empty() && !b.tagged)
                    || b.text.trim().is_empty()
                {
                    continue;
                }
                let Some(pos) = b.text.to_ascii_lowercase().find(&term) else {
                    continue;
                };
                if page.hits.len() >= 50 {
                    page.next = Some(Cursor { note: id, index });
                    return Ok(page);
                }
                let end = pos + term.len();
                page.hits.push(Hit {
                    id,
                    title: head(&title, 100),
                    book: book.clone(),
                    block: b.id.to_owned(),
                    kind: b.kind.to_owned(),
                    before: tail(&b.text[..pos], 48),
                    matched: b.text[pos..end].to_owned(),
                    after: head(&b.text[end..], 80),
                    previous: if index > 1 {
                        tail(&blocks[index - 1].text, 64)
                    } else {
                        String::new()
                    },
                    following: blocks
                        .get(index + 1)
                        .map_or_else(String::new, |v| head(&v.text, 64)),
                });
            }
            // Append image matches after the regular blocks in each note.
            // The cursor counts all reference keys, even skipped matches.
            if let Some((keys, snippet)) = &mut image_queries {
                let owners = (!tag.is_empty()).then(|| {
                    blocks[1..]
                        .iter()
                        .filter(|b| b.tagged)
                        .map(|b| b.id)
                        .collect::<HashSet<_>>()
                });
                if owners.as_ref().is_some_and(HashSet::is_empty) {
                    continue;
                }
                let refs =
                    keys.query_map([id], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?)))?;
                for (offset, reference) in refs.enumerate() {
                    let (asset, block) = reference?;
                    let index = blocks.len() + offset;
                    if index < start
                        || owners
                            .as_ref()
                            .is_some_and(|ids| !ids.contains(block.as_str()))
                    {
                        continue;
                    }
                    let Some((before, matched, after)) = snippet
                        .query_row(params![asset, term], |r| {
                            Ok((
                                r.get::<_, String>(0)?,
                                r.get::<_, String>(1)?,
                                r.get::<_, String>(2)?,
                            ))
                        })
                        .optional()?
                    else {
                        continue;
                    };
                    if page.hits.len() >= 50 {
                        page.next = Some(Cursor { note: id, index });
                        return Ok(page);
                    }
                    page.hits.push(Hit {
                        id,
                        title: head(&title, 100),
                        book: book.clone(),
                        block,
                        kind: "NodeImage".into(),
                        before: tail(&before, 48),
                        matched,
                        after: head(&after, 80),
                        previous: String::new(),
                        following: String::new(),
                    });
                }
            }
        }
        Ok(page)
    }
}
