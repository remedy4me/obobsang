//! Lute keeps one physical cell per slot. Covered slots are empty cells
//! with class=fn__none, never holes like those in an HTML table.
use super::{INVALID, RANGE, children, metadata, row_node};
use crate::{Error, Result, blocks};
use serde_json::{Value, json};

pub(super) const UNSAFE: Error =
    Error::Invalid("无法安全变更此单元格。请检查隐藏内容、富源、标记或扩展属性");
const AREA: Error = Error::Invalid("合并须完整包含至少两个单元格，且不能跨越表头和正文");

#[derive(Clone, Copy)]
pub(super) struct Rect {
    pub r: usize,
    pub c: usize,
    pub h: usize,
    pub w: usize,
}
impl Rect {
    fn contains(self, r: usize, c: usize) -> bool {
        (self.r..self.r + self.h).contains(&r) && (self.c..self.c + self.w).contains(&c)
    }
    fn slots(self) -> impl Iterator<Item = (usize, usize)> {
        (self.r..self.r + self.h).flat_map(move |r| (self.c..self.c + self.w).map(move |c| (r, c)))
    }
}

fn length(cell: &Value, key: &str, remaining: usize) -> Result<usize> {
    let Some(v) = cell["Properties"].get(key) else {
        return Ok(1);
    };
    let s = v.as_str().ok_or(INVALID)?;
    let n = s.parse::<usize>().map_err(|_| INVALID)?;
    if n == 0 || n > remaining || s != n.to_string() {
        return Err(INVALID);
    }
    Ok(n)
}

pub(super) fn hidden(cell: &Value) -> bool {
    cell["Properties"]["class"] == "fn__none"
}

pub(super) fn scan(table: &Value, width: usize) -> Result<Vec<Rect>> {
    let rows = children(table)?;
    let mut covered = vec![false; width * rows.len()];
    let mut spans = vec![];
    for (r, row) in std::iter::once(&rows[0]["Children"][0])
        .chain(&rows[1..])
        .enumerate()
    {
        for (c, cell) in children(row)?.iter().enumerate() {
            let offset = metadata::marker(cell)?;
            let h = length(cell, "rowspan", rows.len() - r)?;
            let w = length(cell, "colspan", width - c)?;
            if r == 0 && h > 1 || hidden(cell) != covered[r * width + c] {
                return Err(INVALID);
            }
            if hidden(cell) {
                if h != 1
                    || w != 1
                    || children(cell)?.len() != offset
                    || cell.get("TableCellRich").is_some()
                {
                    return Err(UNSAFE);
                }
            } else if h > 1 || w > 1 {
                let rect = Rect { r, c, h, w };
                for (y, x) in rect.slots().skip(1) {
                    if std::mem::replace(&mut covered[y * width + x], true) {
                        return Err(INVALID);
                    }
                }
                spans.push(rect);
            }
        }
    }
    Ok(spans)
}

fn at(table: &mut Value, r: usize, c: usize) -> &mut Value {
    &mut row_node(&mut table["Children"][r], r)["Children"][c]
}
fn remove(cell: &mut Value, key: &str) {
    if let Some(props) = cell.get_mut("Properties").and_then(Value::as_object_mut) {
        props.remove(key);
        if props.is_empty() {
            cell.as_object_mut().unwrap().remove("Properties");
        }
    }
}
fn span(cell: &mut Value, key: &str, n: usize) {
    if n > 1 {
        cell["Properties"][key] = json!(n.to_string())
    } else {
        remove(cell, key)
    }
}
fn set(table: &mut Value, rect: Rect, now: &str) -> Result<()> {
    let cell = at(table, rect.r, rect.c);
    span(cell, "rowspan", rect.h);
    span(cell, "colspan", rect.w);
    blocks::touch(cell, now)?;
    blocks::touch(row_node(&mut table["Children"][rect.r], rect.r), now)
}

// An IAL copied from a legacy renderer can restate the old geometry.
// Never rewrite one blindly, nor move it into another cell's content.
fn movable(cell: &Value) -> Result<()> {
    for node in &children(cell)?[metadata::marker(cell)?..] {
        if !matches!(
            node["Type"].as_str(),
            Some(
                "NodeText"
                    | "NodeTextMark"
                    | "NodeBr"
                    | "NodeImage"
                    | "NodeSoftBreak"
                    | "NodeHardBreak"
            )
        ) {
            return Err(UNSAFE);
        }
    }
    Ok(())
}

pub(super) fn merge(
    table: &mut Value,
    width: usize,
    spans: &[Rect],
    area: Rect,
    now: &str,
) -> Result<()> {
    if area.h == 0
        || area.w == 0
        || area.r.saturating_add(area.h) > children(table)?.len()
        || area.c.saturating_add(area.w) > width
        || area.r == 0 && area.h != 1
    {
        return Err(AREA);
    }
    for &s in spans {
        if s.r < area.r + area.h
            && s.r + s.h > area.r
            && s.c < area.c + area.w
            && s.c + s.w > area.c
            && !(area.contains(s.r, s.c) && area.contains(s.r + s.h - 1, s.c + s.w - 1))
        {
            return Err(AREA);
        }
    }
    let mut combined = Vec::new();
    let mut source = None;
    let mut visible = 0;
    for (r, c) in area.slots() {
        let cell = at(table, r, c);
        if hidden(cell) {
            continue;
        }
        visible += 1;
        metadata::detach(cell)?;
        movable(cell)?;
        if visible > 1 && cell["Properties"].get("class").is_some() {
            return Err(UNSAFE);
        }
        // A single rich payload and its exact projection can be moved as
        // one unit. Combining it with other text requires a Lute serializer.
        if let Some(payload) = cell.as_object_mut().unwrap().remove("TableCellRich") {
            if source.is_some() || !combined.is_empty() {
                return Err(UNSAFE);
            }
            source = Some(payload);
        } else if source.is_some() && !children(cell)?.is_empty() {
            return Err(UNSAFE);
        }
        if let Some(Value::Array(parts)) = cell.as_object_mut().unwrap().remove("Children")
            && !parts.is_empty()
        {
            if !combined.is_empty() {
                combined.push(json!({"Type":"NodeBr","Data":"<br />"}))
            }
            combined.extend(parts);
        }
        if visible > 1 {
            remove(cell, "rowspan");
            remove(cell, "colspan");
            cell["Properties"]["class"] = json!("fn__none");
            blocks::touch(cell, now)?;
            blocks::touch(row_node(&mut table["Children"][r], r), now)?;
        }
    }
    if visible < 2 {
        return Err(AREA);
    }
    if let Some(payload) = source {
        at(table, area.r, area.c)["TableCellRich"] = payload;
    }
    if !combined.is_empty() {
        at(table, area.r, area.c)["Children"] = Value::Array(combined)
    }
    set(table, area, now)
}

pub(super) fn split(
    table: &mut Value,
    spans: &[Rect],
    row: usize,
    column: usize,
    now: &str,
) -> Result<()> {
    let &rect = spans
        .iter()
        .find(|s| (s.r, s.c) == (row, column))
        .ok_or(RANGE)?;
    movable(at(table, row, column))?;
    metadata::detach(at(table, row, column))?;
    for (r, c) in rect.slots().skip(1) {
        let cell = at(table, r, c);
        metadata::detach(cell)?;
        remove(cell, "class");
        remove(cell, "rowspan");
        remove(cell, "colspan");
        blocks::touch(cell, now)?;
        blocks::touch(row_node(&mut table["Children"][r], r), now)?;
    }
    set(table, Rect { h: 1, w: 1, ..rect }, now)
}

fn discard(cell: &Value) -> Result<()> {
    if cell.get("TableCellRich").is_some()
        || cell.get("ID").is_some()
        || cell["Properties"].get("id").is_some()
    {
        return Err(UNSAFE);
    }
    movable(cell)
}

// Perform this after inserting a stripe, or before removing one. If the
// anchor is deleted but its span survives, transfer it to the next slot.
pub(super) fn stripe(
    table: &mut Value,
    spans: &[Rect],
    rows: bool,
    index: usize,
    insert: bool,
    now: &str,
) -> Result<()> {
    for &s in spans {
        let (start, size, key) = if rows {
            (s.r, s.h, "rowspan")
        } else {
            (s.c, s.w, "colspan")
        };
        if index < start
            || index >= start + size
            || insert && index == start
            || !insert && size == 1
        {
            continue;
        }
        movable(at(table, s.r, s.c))?;
        metadata::detach(at(table, s.r, s.c))?;
        if insert {
            let slots = if rows {
                Rect {
                    r: index,
                    h: 1,
                    ..s
                }
            } else {
                Rect {
                    c: index,
                    w: 1,
                    ..s
                }
            };
            for (r, c) in slots.slots() {
                let cell = at(table, r, c);
                cell.as_object_mut().unwrap().remove("Children");
                cell["Properties"]["class"] = json!("fn__none");
            }
        }
        let (r, c) = if !insert && index == start {
            let (r, c) = if rows { (s.r + 1, s.c) } else { (s.r, s.c + 1) };
            let dst = at(table, r, c);
            metadata::detach_alignment(dst)?;
            if dst.as_object().unwrap().keys().any(|k| {
                !matches!(
                    k.as_str(),
                    "Type" | "Data" | "Properties" | "TableCellAlign" | "Children"
                )
            }) || dst["Properties"]
                .as_object()
                .unwrap()
                .keys()
                .any(|k| !matches!(k.as_str(), "class" | "rowspan" | "colspan"))
            {
                return Err(UNSAFE);
            }
            let align = dst["TableCellAlign"].clone();
            let mut moved = at(table, s.r, s.c).take();
            if !rows {
                metadata::detach_alignment(&mut moved)?;
                if align.is_null() {
                    moved.as_object_mut().unwrap().remove("TableCellAlign");
                } else {
                    moved["TableCellAlign"] = align;
                }
            }
            *at(table, r, c) = moved;
            (r, c)
        } else {
            (s.r, s.c)
        };
        let cell = at(table, r, c);
        span(cell, key, if insert { size + 1 } else { size - 1 });
        blocks::touch(cell, now)?;
        blocks::touch(row_node(&mut table["Children"][r], r), now)?;
    }
    if !insert {
        if rows {
            let row = &table["Children"][index];
            if row.get("ID").is_some() || row["Properties"].get("id").is_some() {
                return Err(UNSAFE);
            }
            for cell in children(row)? {
                discard(cell)?
            }
        } else {
            for r in 0..children(table)?.len() {
                discard(at(table, r, index))?
            }
        }
    }
    Ok(())
}
