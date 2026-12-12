//! Convert local LaTeX to presentation MathML. Unrecognized or overly complex
//! expressions keep their source in the reader. Never run a TeX interpreter.
use crate::{Error, Result};
use math_core::{LatexToMathML, MathCoreConfig, MathDisplay, MaxExpansions, TaggingStrategy};
use serde::{Deserialize, Serialize};
use std::io::{self, Read};

pub const WORKER_FLAG: &str = "--obobsang-math-worker";
const FAILURE: &str = "无法排版公式";
const MAX_INPUT: usize = 64 << 10;

#[derive(Serialize, Deserialize, Clone)]
pub struct Formula {
    pub source: String,
    pub display: bool,
}

fn check(items: &[Formula]) -> Result<()> {
    if items.len() > 32 || items.iter().map(|i| i.source.len()).sum::<usize>() > MAX_INPUT {
        return Err(Error::Invalid("每批最多 32 条公式，合计不超过 64 KiB"));
    }
    Ok(())
}

pub fn render(items: Vec<Formula>) -> Result<Vec<Option<String>>> {
    check(&items)?;
    if items.is_empty() {
        return Ok(vec![]);
    }
    crate::worker::invoke(items, WORKER_FLAG, 2 << 20, FAILURE, "公式排版超时")
}

fn supported(source: &str) -> bool {
    if source.len() > 32 << 10 || source.trim().is_empty() {
        return false;
    }
    let mut depth = 0usize;
    let mut commands = 0;
    for (i, b) in source.bytes().enumerate() {
        match b {
            b'{' | b'[' => {
                depth += 1;
                if depth > 48 {
                    return false;
                }
            }
            b'}' | b']' => depth = depth.saturating_sub(1),
            b'\\' => {
                commands += 1;
                let cmd = source[i + 1..]
                    .split(|ch: char| !ch.is_ascii_alphabetic())
                    .next()
                    .unwrap_or("");
                if commands > 256
                    || cmd.starts_with("html")
                    || matches!(
                        cmd,
                        "def"
                            | "gdef"
                            | "let"
                            | "newcommand"
                            | "renewcommand"
                            | "providecommand"
                            | "href"
                            | "url"
                            | "includegraphics"
                            | "style"
                            | "class"
                            | "cssId"
                            | "require"
                    )
                {
                    return false;
                }
            }
            _ => {}
        }
    }
    true
}

fn convert(items: &[Formula]) -> Result<Vec<Option<String>>> {
    check(items)?;
    let config = MathCoreConfig {
        xml_namespace: true,
        annotation: false,
        ignore_unknown_commands: false,
        max_expansions: MaxExpansions(64),
        tags: TaggingStrategy::None,
        ..Default::default()
    };
    let converter = LatexToMathML::new(config, vec![]).map_err(|_| Error::Invalid(FAILURE))?;
    let mut remaining: usize = 1 << 20;
    Ok(items
        .iter()
        .map(|item| {
            if !supported(&item.source) {
                return None;
            }
            let display = if item.display {
                MathDisplay::Block
            } else {
                MathDisplay::Inline
            };
            let result = converter
                .convert_with_local_state(&item.source, display)
                .ok()?
                .mathml;
            if result.len() > 256 << 10 || result.len() > remaining {
                return None;
            }
            remaining -= result.len();
            Some(result)
        })
        .collect())
}

pub fn worker() -> Result<()> {
    let items: Vec<Formula> =
        serde_json::from_reader(io::stdin().lock().take((MAX_INPUT * 6 + 4096) as u64))
            .map_err(|_| Error::Invalid(FAILURE))?;
    let result = convert(&items)?;
    serde_json::to_writer(io::stdout().lock(), &result).map_err(|_| Error::Invalid(FAILURE))
}

#[cfg(test)]
mod tests {
    use super::*;
    fn item(s: &str) -> Formula {
        Formula {
            source: s.into(),
            display: true,
        }
    }
    #[test]
    fn local_display_with_source_fallback() {
        let expressions = [
            r"\frac{a}{b}",
            r"\begin{pmatrix} a & b \\ x < y & z \end{pmatrix}",
            r"\href{https://example.org}{x}",
            r"\newcommand{\boom}{y}",
            r"\unavailable{x}",
            r"x^2",
        ];
        let converted = convert(&expressions.map(item)).unwrap();
        assert!(converted[0].as_ref().unwrap().contains("<mfrac"));
        let matrix = converted[1].as_ref().unwrap();
        assert!(
            matrix.contains("<mtable") && matrix.contains("&lt;"),
            "{matrix}"
        );
        assert_eq!(&converted[2..5], &[None, None, None]);
        assert!(converted[5].as_ref().unwrap().contains("<msup"));
    }
    #[test]
    fn limit_work_and_keep_indices() {
        assert!(convert(&vec![item("x"); 33]).is_err());
        assert!(convert(&[item(&"x".repeat(MAX_INPUT + 1))]).is_err());
        let items = [
            item(&"{a".repeat(49)),
            item(&"x".repeat(32769)),
            item(&r"\frac".repeat(300)),
            item("a+b"),
        ];
        let values = convert(&items).unwrap();
        assert_eq!(values.len(), items.len());
        assert!(values[..3].iter().all(Option::is_none));
        assert!(values[3].is_some());
    }
}
