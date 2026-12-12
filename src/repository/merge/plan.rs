use super::{Change, Delta, LIMIT, Plan, Preview, Side, UNSAFE, Version, links};
use crate::Result;
use std::collections::{BTreeMap, BTreeSet, HashMap, VecDeque};

type Files = BTreeMap<String, Version>;

fn unique_contents(files: &Files) -> HashMap<[u8; 32], Option<&str>> {
    let mut unique = HashMap::new();
    for (path, file) in files {
        if file.size > 0
            && !path.ends_with(".sy")
            && !path.contains("/.siyuan/")
            && !path.ends_with(".tmp")
        {
            unique
                .entry(file.content)
                .and_modify(|v| *v = None)
                .or_insert(Some(path.as_str()));
        }
    }
    unique
}

/// Match live documents by ID, ordinary moves only by unique, unchanged
/// nonempty content. Never treat a still-present original as a rename.
fn align(base: &Files, mut files: Files, docs: &mut HashMap<String, String>) -> Result<Files> {
    let mut moves = Vec::new();
    let original = unique_contents(base);
    let current = unique_contents(&files);
    for (path, file) in &files {
        if base.contains_key(path) {
            continue;
        }
        let previous = if let Some(id) = links::document(path) {
            Some(
                docs.entry(id.to_owned())
                    .or_insert_with(|| path.clone())
                    .as_str(),
            )
        } else if let Some(Some(old)) = original.get(&file.content)
            && current.get(&file.content) == Some(&Some(path.as_str()))
        {
            Some(*old)
        } else {
            None
        };
        if let Some(old) = previous
            && !files.contains_key(old)
        {
            moves.push((path.clone(), old.to_owned()));
        }
    }
    for (path, old) in moves {
        let file = files.remove(&path).ok_or(UNSAFE)?;
        if files.insert(old, file).is_some() {
            return Err(UNSAFE);
        }
    }
    Ok(files)
}

fn delta(base: Option<&Version>, file: Option<&Version>) -> Delta {
    match (base, file) {
        (None, None) => Delta::Unchanged,
        (None, Some(_)) => Delta::Add,
        (Some(_), None) => Delta::Remove,
        (Some(a), Some(b)) if a.path != b.path => {
            if a.content == b.content {
                Delta::Move
            } else {
                Delta::MoveModify
            }
        }
        (Some(a), Some(b)) if a.content != b.content => Delta::Modify,
        (Some(a), Some(b)) if a.updated / 1000 != b.updated / 1000 => Delta::Metadata,
        _ => Delta::Unchanged,
    }
}

fn changed(delta: Delta) -> bool {
    !matches!(delta, Delta::Unchanged | Delta::Metadata)
}

fn same(a: Option<&Version>, b: Option<&Version>) -> bool {
    match (a, b) {
        (Some(a), Some(b)) => a.path == b.path && a.content == b.content,
        (None, None) => true,
        _ => false,
    }
}

impl Change {
    fn decide(&mut self) {
        let a = self.local.as_ref();
        let b = self.cloud.as_ref();
        let base = self.base.as_ref();
        let mut choice = Side::Local;
        if same(a, b) {
            if let (Some(a), Some(b)) = (a, b)
                && (b.updated, &b.id) > (a.updated, &a.id)
            {
                choice = Side::Cloud;
            }
        } else if !changed(self.local_delta) {
            choice = Side::Cloud;
        } else if changed(self.cloud_delta) {
            self.conflict = match (a, b) {
                (None, _) => Some("local-remove-cloud-upsert"),
                (_, None) => Some("local-upsert-cloud-remove"),
                (Some(a), Some(b)) if a.path != b.path => Some("divergent-move"),
                (Some(a), Some(b)) => {
                    // DejaVu ignores a local fold-only change. Only take this
                    // shortcut for fully parsed equal trees after stripping the
                    // fold properties; title, body and order must still match.
                    if let Some(base) = base
                        && base.path == a.path
                        && (base.links.folded || a.links.folded)
                        && base.links.normalized.is_some()
                        && base.links.normalized == a.links.normalized
                    {
                        choice = Side::Cloud;
                        None
                    } else {
                        if b.updated.saturating_sub(a.updated) > 7 * 60 * 1000 {
                            choice = Side::Cloud;
                        }
                        Some("local-upsert-cloud-upsert")
                    }
                }
            }
        }
        if choice == Side::Cloud && b.is_some_and(|f| f.path.ends_with(".tmp")) {
            choice = Side::Local;
        }
        self.suggested = choice;
    }
}

fn protect(preview: &mut Preview, edges: &[(usize, usize)]) -> Result<()> {
    // Each guarded pair forbids exactly one mixed outcome. Propagate the
    // possibility of choosing either side through affected dependencies.
    let items = &mut preview.changes;
    let mut incident = vec![Vec::new(); items.len()];
    for (n, &(a, b)) in edges.iter().enumerate() {
        incident[a].push(n);
        incident[b].push(n);
    }
    let mut work = (0..edges.len()).collect::<VecDeque<_>>();
    let mut active = vec![false; edges.len()];
    let mut budget = 32usize << 20;
    while let Some(n) = work.pop_front() {
        if active[n] {
            continue;
        }
        let (a, b) = edges[n];
        if (items[a].conflict.is_none() && items[a].suggested == Side::Cloud)
            || (items[b].conflict.is_none() && items[b].suggested == Side::Local)
        {
            continue;
        }
        active[n] = true;
        for (i, j) in [(a, b), (b, a)] {
            budget = budget.checked_sub(items[j].path.len()).ok_or(LIMIT)?;
            let other = items[j].path.clone();
            items[i].related.push(other);
            if items[i].conflict.is_none() {
                items[i].conflict = Some("linked-path");
                work.extend(&incident[i]);
            }
        }
    }
    for item in items {
        item.related.sort_unstable();
        item.related.dedup();
        preview.conflicts += usize::from(item.conflict.is_some());
    }
    Ok(())
}

pub(super) fn plan(mut preview: Preview, [mut base, local, cloud]: [Files; 3]) -> Result<Plan> {
    let mut docs = base
        .keys()
        .filter_map(|path| links::document(path).map(|id| (id.to_owned(), path.clone())))
        .collect();
    let mut local = align(&base, local, &mut docs)?;
    let mut cloud = align(&base, cloud, &mut docs)?;
    let paths = base
        .keys()
        .chain(local.keys())
        .chain(cloud.keys())
        .cloned()
        .collect::<BTreeSet<_>>();
    let mut unchanged = Vec::new();
    let ignore_changed = cloud.contains_key("/.siyuan/syncignore")
        && !same(
            cloud.get("/.siyuan/syncignore"),
            local.get("/.siyuan/syncignore"),
        );
    for path in paths {
        let b = base.remove(&path);
        let l = local.remove(&path);
        let r = cloud.remove(&path);
        let ld = delta(b.as_ref(), l.as_ref());
        let rd = delta(b.as_ref(), r.as_ref());
        if ld == Delta::Unchanged && rd == Delta::Unchanged {
            if let Some(f) = l {
                unchanged.push(f);
            }
            continue;
        }
        let mut item = Change {
            path,
            base: b,
            local: l,
            cloud: r,
            local_delta: ld,
            cloud_delta: rd,
            conflict: None,
            suggested: Side::Local,
            related: Vec::new(),
        };
        item.decide();
        if ignore_changed
            && item.cloud.is_none()
            && item.local.is_some()
            && item.suggested == Side::Cloud
        {
            // Do not infer that a remote ignore-rule change means deletion.
            item.conflict = Some("syncignore-remove");
            item.suggested = Side::Local;
        }
        preview.changes.push(item);
    }
    let incompatible = links::Edges::new(&preview.changes, &unchanged)?
        .0
        .into_iter()
        .collect::<Vec<_>>();
    protect(&mut preview, &incompatible)?;
    Ok(Plan {
        preview,
        unchanged,
        incompatible,
    })
}
