//! On-demand, plain text only. Never resolve a client-supplied path and never
//! materialize the selected file or a second layer of encrypted data on disk.
use super::{Change, Error, Plan, Result, STALE, Version, files::Inputs, key, links};
use crate::{siyuan, unique_json};
use serde::Serialize;
use serde_json::Value;
use std::{collections::HashSet, path::Path};

#[derive(Serialize)]
pub struct Comparison {
    pub base: Option<Text>,
    pub local: Option<Text>,
    pub cloud: Option<Text>,
}

#[derive(Serialize)]
pub struct Text {
    pub title: String,
    pub body: String,
    pub truncated: bool,
}

fn sides(change: &Change) -> [Option<&Version>; 3] {
    [
        change.base.as_ref(),
        change.local.as_ref(),
        change.cloud.as_ref(),
    ]
}

fn versions(plan: &Plan) -> impl Iterator<Item = (usize, &Version)> {
    // Unchanged files have equal bytes on all three sides. The retained
    // version specifically came from the local tip (side 1).
    plan.unchanged
        .iter()
        .map(|v| (1, v))
        .chain(plan.preview.changes.iter().flat_map(|change| {
            sides(change)
                .into_iter()
                .enumerate()
                .filter_map(|(i, v)| v.map(|v| (i, v)))
        }))
}

fn plain_notebook(raw: &[u8]) -> bool {
    let Some(text) = std::str::from_utf8(raw).ok() else {
        return false;
    };
    let text = text.trim_start_matches('\u{feff}');
    if unique_json::check(text).is_err() {
        return false;
    }
    let Ok(Value::Object(config)) = serde_json::from_str(text) else {
        return false;
    };
    config.iter().all(|(k, v)| {
        if k.eq_ignore_ascii_case("encrypted") {
            k == "encrypted" && v == false
        } else if k.eq_ignore_ascii_case("boxCrypt") {
            k == "boxCrypt" && v.is_null()
        } else {
            true
        }
    })
}

fn hidden(path: &str) -> bool {
    const PRIVATE: &[&str] = &[
        "config",
        "conf",
        "configs",
        "configuration",
        "credentials",
        "secrets",
        "secret",
        "keys",
        "key",
        "keyfile",
        "password",
        "backup",
        "backups",
        "scripts",
        "script",
        "plugins",
        "plugin",
        "snippets",
        "templates",
        "widgets",
        "repo",
        "storage",
        "history",
        "trash",
        "cache",
        "logs",
        "encrypted",
        "crypto",
        "pem",
        "p12",
        "js",
        "mjs",
        "ts",
        "sh",
        "bat",
        "cmd",
        "ps1",
        "py",
        "html",
        "json",
        "env",
    ];
    path.trim_start_matches('/').split('/').any(|segment| {
        segment.starts_with('.')
            || segment.trim() != segment
            || segment.contains('%')
            || segment
                .split(['.', '-', '_', ' '])
                .any(|part| PRIVATE.contains(&part))
    })
}

fn eligible(version: &Version) -> bool {
    if version.size > 1 << 20 {
        return false;
    }
    let lower = version.path.to_lowercase();
    !hidden(&lower)
        && (links::document(&version.path).is_some()
            || lower
                .rsplit_once('.')
                .is_some_and(|(_, ext)| matches!(ext, "txt" | "md" | "markdown")))
}

// Lock a scope across all three snapshots, including transitions such as a
// newly encrypted notebook with an old plaintext version in the base.
fn scope(inputs: &Inputs, plan: &Plan, change: &Change) -> Result<HashSet<String>> {
    let mut ancestors = HashSet::new();
    let targets = sides(change)
        .into_iter()
        .flatten()
        .filter(|v| eligible(v))
        .map(|v| v.content)
        .collect::<Vec<_>>();
    // A byte-for-byte copy can be a separate change (ambiguous rename).
    // Check its scope too, without retaining unbounded prefix sets.
    for (_, file) in versions(plan).filter(|(_, v)| targets.contains(&v.content)) {
        let path = file.path.to_lowercase();
        for (i, _) in path.match_indices('/') {
            ancestors.insert(path[..i].to_owned());
            if ancestors.len() > 1024 {
                return Ok(HashSet::from([String::new()]));
            }
        }
    }
    let mut blocked = HashSet::new();
    let mut remaining = 4u64 << 20;
    let mut files = 0;
    for (side, file) in versions(plan) {
        let path = file.path.to_lowercase();
        let Some((root, name)) = path.rsplit_once("/.siyuan/") else {
            continue;
        };
        if !ancestors.contains(root) || blocked.contains(root) {
            continue;
        }
        let deny = match name {
            "notebook-crypto-backup.json" => true,
            "conf.json" => {
                files += 1;
                if files <= 32
                    && let Some(left) = remaining.checked_sub(file.size)
                {
                    remaining = left;
                    inputs
                        .text_bytes(side, file)?
                        .is_none_or(|bytes| !plain_notebook(&bytes))
                } else {
                    true
                }
            }
            _ => false,
        };
        if deny {
            blocked.insert(root.to_owned());
        }
    }
    Ok(blocked)
}

fn unsafe_text(text: &str) -> bool {
    if text
        .chars()
        .any(|c| c.is_control() && !matches!(c, '\t' | '\n' | '\r'))
    {
        return true;
    }
    let lower = text.to_ascii_lowercase();
    let trimmed = lower.trim_start();
    trimmed.starts_with("#!")
        || text.trim_start().starts_with("SENC")
        || text.trim_start().starts_with("SYAE")
        || [
            "<script",
            "javascript:",
            "-----begin private key",
            "-----begin rsa private key",
            "-----begin openssh private key",
            "\"wrappeddek\"",
            "\"historykeks\"",
            "\"kekmac\"",
            "\"boxcrypt\"",
            "\"backupid\"",
        ]
        .iter()
        .any(|s| lower.contains(s))
}

// Project display text only. Unknown nodes, destinations, raw HTML,
// executable embeds and code blocks have no fallback to arbitrary Data.
fn body(node: &Value, output: &mut String, omitted: &mut bool) {
    let kind = node["Type"].as_str().unwrap_or("");
    match kind {
        "NodeText" | "NodeMathBlockContent" | "NodeInlineMathContent" => {
            output.push_str(node["Data"].as_str().unwrap_or_default());
            return;
        }
        "NodeTextMark" => {
            output.push_str(&siyuan::mark_text(node));
            return;
        }
        "NodeSoftBreak" | "NodeHardBreak" => {
            output.push('\n');
            return;
        }
        "NodeListItem" => output.push_str("- "),
        "NodeHeading" => {
            let level = node["HeadingLevel"].as_u64().unwrap_or(1).clamp(1, 6);
            output.push_str(&"#".repeat(level as usize));
            output.push(' ');
        }
        "NodeDocument" | "NodeParagraph" | "NodeBlockquote" | "NodeList" | "NodeCallout"
        | "NodeSuperBlock" | "NodeTable" | "NodeTableHead" | "NodeTableRow" | "NodeTableCell"
        | "NodeMathBlock" | "NodeInlineMath" | "NodeStrong" | "NodeEmphasis" | "NodeLink"
        | "NodeStrikethrough" => (),
        "NodeKramdownBlockIAL"
        | "NodeKramdownSpanIAL"
        | "NodeMathBlockOpenMarker"
        | "NodeMathBlockCloseMarker"
        | "NodeLinkDest"
        | "NodeThematicBreak" => return,
        _ => {
            *omitted = true;
            return;
        }
    }
    if let Some(children) = node["Children"].as_array() {
        for child in children {
            body(child, output, omitted);
        }
    }
    match kind {
        "NodeParagraph" | "NodeHeading" | "NodeMathBlock" | "NodeTable" => output.push_str("\n\n"),
        "NodeTableCell" => output.push('\t'),
        "NodeTableRow" => output.push('\n'),
        _ => (),
    }
}

fn shorten(text: &mut String, limit: usize) -> bool {
    if let Some((offset, _)) = text.char_indices().nth(limit) {
        text.truncate(offset);
        true
    } else {
        false
    }
}

fn project(file: &Version, raw: &[u8]) -> Option<Text> {
    let source = std::str::from_utf8(raw)
        .ok()?
        .trim_start_matches('\u{feff}');
    let mut truncated = false;
    let (mut title, mut text) = if let Some(id) = links::document(&file.path) {
        let (actual, draft) = siyuan::parse(source).ok()?;
        let doc: Value = serde_json::from_str(source).ok()?;
        if actual != id || doc["Properties"].get("id").is_some_and(|v| v != id) {
            return None;
        }
        let mut text = String::new();
        body(&doc, &mut text, &mut truncated);
        text.truncate(text.trim_end().len());
        (draft.title, text)
    } else {
        (file.path.rsplit('/').next()?.to_owned(), source.to_owned())
    };
    if unsafe_text(&text) || unsafe_text(&title) {
        return None;
    }
    truncated |= shorten(&mut title, 512);
    truncated |= shorten(&mut text, 20_000 - title.chars().count());
    Some(Text {
        title,
        body: text,
        truncated,
    })
}

/// Re-verify all three tips and the exact preview selection before returning
/// any text. Missing, private, oversized or unsupported versions are None.
pub fn compare(
    base: &Path,
    local: &Path,
    cloud: &Path,
    secret: &str,
    token: &str,
    path: &str,
) -> Result<Comparison> {
    if path.len() > 4097 || token.len() != 64 {
        return Err(STALE);
    }
    let mut inputs = Inputs::new([base, local, cloud], key(secret)?)?;
    let plan = inputs.read(None)?;
    if token != plan.preview.token {
        return Err(STALE);
    }
    let change = plan
        .preview
        .changes
        .iter()
        .find(|c| c.path == path)
        .ok_or(Error::Invalid("请选择当前预览中的变更项"))?;
    let blocked = scope(&inputs, &plan, change)?;
    let visible = |v: &Version| {
        if !eligible(v) {
            return false;
        }
        let path = v.path.to_lowercase();
        !path
            .match_indices('/')
            .any(|(i, _)| blocked.contains(&path[..i]))
    };
    let mut output = [None, None, None];
    for (side, version) in sides(change).into_iter().enumerate() {
        let Some(file) = version.filter(|v| visible(v)) else {
            continue;
        };
        // A renamed script or hidden file must not become visible simply
        // because one side of the move now ends in .txt.
        if versions(&plan).any(|(_, v)| v.content == file.content && !visible(v)) {
            continue;
        }
        if let Some(bytes) = inputs.text_bytes(side, file)? {
            output[side] = project(file, &bytes);
        }
    }
    inputs.recheck(true)?;
    let [base, local, cloud] = output;
    Ok(Comparison { base, local, cloud })
}
