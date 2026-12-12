//! Offline three-way merge of independently verified DejaVu snapshots.
//! The result is another encrypted repository. No input is ever checked out.
mod compare;
mod files;
pub(super) mod links;
mod plan;

use super::{Error, Result, Snapshot, key};
pub use compare::{Comparison, Text, compare};
use serde::{Deserialize, Serialize};
use std::{collections::HashMap, path::Path};

const LIMIT: Error = Error::Invalid("合并涉及的文件、大小或关联数量超过限制");
const STALE: Error = Error::Invalid("仓库或预览版本已变化，请重新预览");
const CHOICE: Error = Error::Invalid("请为每个冲突精确选择一次本地或远端版本");
const UNSAFE: Error = Error::Invalid("合并会形成重复路径、重复文档或破坏关联，请调整选择");

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Side {
    Local,
    Cloud,
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Choice {
    pub path: String,
    pub side: Side,
}

#[derive(Debug, PartialEq, Eq, Clone, Copy, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Delta {
    Unchanged,
    Metadata,
    Add,
    Modify,
    Remove,
    Move,
    MoveModify,
}

#[derive(Debug, Serialize)]
pub struct Version {
    pub path: String,
    pub id: String,
    pub size: u64,
    pub updated: i64,
    #[serde(skip)]
    content: [u8; 32],
    #[serde(skip)]
    links: links::Links,
}

#[derive(Debug, Serialize)]
pub struct Change {
    /// Stable selection key. Use the path from the preview, even for a move.
    pub path: String,
    pub base: Option<Version>,
    pub local: Option<Version>,
    pub cloud: Option<Version>,
    pub local_delta: Delta,
    pub cloud_delta: Delta,
    pub conflict: Option<&'static str>,
    pub suggested: Side,
    pub related: Vec<String>,
}

#[derive(Debug, Serialize)]
pub struct Preview {
    pub token: String,
    pub base: String,
    pub local: String,
    pub cloud: String,
    pub changes: Vec<Change>,
    pub conflicts: usize,
    /// Files whose interior could not be scanned for document dependencies.
    pub unscanned: usize,
}

struct Plan {
    preview: Preview,
    unchanged: Vec<Version>,
    /// Forbidden pairs of (local version, cloud version).
    incompatible: Vec<(usize, usize)>,
}

impl Plan {
    fn resolve(self, choices: Vec<Choice>) -> Result<Vec<Version>> {
        let mut selected = HashMap::new();
        for choice in choices {
            if selected.insert(choice.path, choice.side).is_some() {
                return Err(CHOICE);
            }
        }
        let mut sides = Vec::new();
        for change in &self.preview.changes {
            sides.push(if change.conflict.is_some() {
                selected.remove(&change.path).ok_or(CHOICE)?
            } else {
                change.suggested
            });
        }
        if !selected.is_empty() {
            return Err(CHOICE);
        }
        for (a, b) in self.incompatible {
            if sides[a] == Side::Local && sides[b] == Side::Cloud {
                return Err(UNSAFE);
            }
        }
        let mut files = self.unchanged;
        for (item, side) in self.preview.changes.into_iter().zip(sides) {
            if let Some(file) = match side {
                Side::Local => item.local,
                Side::Cloud => item.cloud,
            } {
                files.push(file);
            }
        }
        files.sort_unstable_by(|a, b| a.path.cmp(&b.path));
        files::validate_paths(&files)?;
        Ok(files)
    }
}

pub fn preview(base: &Path, local: &Path, cloud: &Path, secret: &str) -> Result<Preview> {
    let mut inputs = files::Inputs::new([base, local, cloud], key(secret)?)?;
    let plan = inputs.read(None)?;
    inputs.recheck(false)?;
    Ok(plan.preview)
}

/// Publish a new repository containing the three input tips and merged snapshot.
/// Never accepts fallback choices or implicit overwrites on a stale preview.
pub fn apply(
    base: &Path,
    local: &Path,
    cloud: &Path,
    output: &Path,
    secret: &str,
    token: &str,
    choices: Vec<Choice>,
) -> Result<Snapshot> {
    let mut inputs = files::Inputs::new([base, local, cloud], key(secret)?)?;
    let destination = inputs.destination(output)?;
    let stage = super::private_dir(&destination.parent)?;
    let plan = inputs.read(Some(stage.path()))?;
    if token != plan.preview.token {
        return Err(STALE);
    }
    let result = inputs.write(stage.path(), plan.resolve(choices)?, output)?;
    inputs.recheck(true)?;
    inputs.publish(destination, stage)?;
    Ok(result)
}
