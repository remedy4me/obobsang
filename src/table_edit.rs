//! Rectangular Lute tables with a single header row.
mod grid;
mod metadata;
mod text;
use crate::{Error, Result, blocks};
use serde::Deserialize;
use serde_json::{Value, json};
pub(crate) use text::source_fields;

#[derive(Debug, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum TableEdit {
    Create {
        index: usize,
        rows: usize,
        columns: usize,
    },
    InsertColumn {
        index: usize,
        column: usize,
    },
    DeleteColumn {
        index: usize,
        column: usize,
    },
    Cell {
        index: usize,
        row: usize,
        column: usize,
        text: String,
    },
    Fragment {
        index: usize,
        row: usize,
        column: usize,
        fragment: usize,
        text: String,
    },
    Merge {
        index: usize,
        row: usize,
        column: usize,
        rows: usize,
        columns: usize,
    },
    Split {
        index: usize,
        row: usize,
        column: usize,
    },
    InsertRow {
        index: usize,
        row: usize,
    },
    DeleteRow {
        index: usize,
        row: usize,
    },
    Align {
        index: usize,
        column: usize,
        align: u8,
    },
}

const INVALID: Error = Error::Invalid("表格行列、合并标记或对齐信息不受支持");
const RANGE: Error = Error::Invalid("表格行列位置或对齐方式无效");

fn node_shape(node: &Value, kind: &str) -> Result<()> {
    if node["Type"] != kind
        || node.as_object().is_none_or(|fields| {
            fields.keys().any(|k| {
                (k.eq_ignore_ascii_case("TableCellRich")
                    && (kind != "NodeTableCell" || k != "TableCellRich"))
                    || k.eq_ignore_ascii_case("rowspan")
                    || k.eq_ignore_ascii_case("colspan")
            })
        })
    {
        return Err(INVALID);
    }
    if !node["Properties"].is_null() {
        for (key, val) in node["Properties"].as_object().ok_or(INVALID)? {
            match key.to_ascii_lowercase().as_str() {
                "custom-sy-table-rich"
                    if kind == "NodeTable" && key == "custom-sy-table-rich" && val == "1" => {}
                "rowspan" | "colspan"
                    if kind == "NodeTableCell" && matches!(key.as_str(), "rowspan" | "colspan") => {
                }
                "class"
                    if kind == "NodeTableCell"
                        && (key != "class"
                            || val.as_str().is_none_or(|s| {
                                s != "fn__none" && s.split_whitespace().any(|p| p == "fn__none")
                            })) =>
                {
                    return Err(INVALID);
                }
                "custom-sy-table-rich" | "rowspan" | "colspan" | "align" => return Err(INVALID),
                "style" if kind == "NodeTableCell" && key == "style" => {
                    metadata::style(node)?;
                }
                "style"
                    if val
                        .as_str()
                        .is_none_or(|s| s.to_ascii_lowercase().contains("text-align")) =>
                {
                    return Err(INVALID);
                }
                _ => (),
            }
        }
    }
    Ok(())
}

fn children(node: &Value) -> Result<&[Value]> {
    if node["Children"].is_null() {
        return Ok(&[]);
    }
    Ok(node["Children"].as_array().ok_or(INVALID)?)
}

fn check_aligns(node: &Value, width: usize) -> Result<()> {
    if !node["TableAligns"].is_null() {
        let aligns = node["TableAligns"].as_array().ok_or(INVALID)?;
        if aligns.len() != width || aligns.iter().any(|a| !matches!(a.as_u64(), Some(0..=3))) {
            return Err(INVALID);
        }
    }
    Ok(())
}

fn validate(table: &Value) -> Result<(usize, Vec<grid::Rect>)> {
    let mut rich = false;
    node_shape(table, "NodeTable")?;
    let rows = children(table)?;
    let head = rows.first().ok_or(INVALID)?;
    node_shape(head, "NodeTableHead")?;
    let [header] = children(head)? else {
        return Err(INVALID);
    };
    let width = children(header)?.len();
    if !(1..=256).contains(&width) || width * rows.len() > 50000 {
        return Err(INVALID);
    }
    check_aligns(table, width)?;
    for (i, row) in std::iter::once(header).chain(&rows[1..]).enumerate() {
        node_shape(row, "NodeTableRow")?;
        check_aligns(row, width)?;
        let cells = children(row)?;
        if cells.len() != width {
            return Err(INVALID);
        }
        for cell in cells {
            node_shape(cell, "NodeTableCell")?;
            let tag = if i == 0 { "th" } else { "td" };
            if !cell["Data"].is_null() && cell["Data"] != tag
                || !cell["TableCellAlign"].is_null()
                    && !matches!(cell["TableCellAlign"].as_u64(), Some(0..=3))
            {
                return Err(INVALID);
            }
            children(cell)?;
            rich |= cell.get("TableCellRich").is_some();
        }
    }
    if rich != (table["Properties"]["custom-sy-table-rich"] == "1") {
        return Err(INVALID);
    }
    Ok((width, grid::scan(table, width)?))
}

fn row_node(row: &mut Value, number: usize) -> &mut Value {
    if number == 0 {
        &mut row["Children"][0]
    } else {
        row
    }
}

fn empty_cell(header: bool, column: usize) -> Value {
    if header {
        json!({"Type":"NodeTableCell","Data":"th","Children":[
            {"Type":"NodeText","Data":format!("列 {}", column + 1)}
        ]})
    } else {
        json!({"Type":"NodeTableCell","Data":"td"})
    }
}

fn new_table(db: &rusqlite::Connection, now: &str, rows: usize, columns: usize) -> Result<Value> {
    if !(1..=256).contains(&columns) || rows == 0 || rows >= 50000 / columns {
        return Err(RANGE);
    }
    let id = blocks::new_id(db, now)?;
    let header: Vec<_> = (0..columns).map(|i| empty_cell(true, i)).collect();
    let mut entries = Vec::with_capacity(rows + 1);
    entries.push(json!({"Type":"NodeTableHead","Data":"thead","Children":[
        {"Type":"NodeTableRow","Data":"tr","Children":header}
    ]}));
    let body = vec![empty_cell(false, 0); columns];
    entries.resize(
        rows + 1,
        json!({"Type":"NodeTableRow","Data":"tr","Children":body}),
    );
    let mut table = json!({"Type":"NodeTable","ID":id,"Properties":{"id":id,"updated":now},
        "TableAligns":vec![0; columns]});
    table["Children"] = Value::Array(entries);
    Ok(table)
}

fn resize_column<T>(items: &mut Vec<T>, column: usize, insert: bool, default: T) {
    if insert {
        items.insert(column, default);
    } else {
        items.remove(column);
    }
}

fn change_column(
    table: &mut Value,
    column: usize,
    width: usize,
    insert: bool,
    now: &str,
) -> Result<()> {
    if insert {
        if column > width || width == 256 || (width + 1) * children(table)?.len() > 50000 {
            return Err(RANGE);
        }
    } else if column >= width || width <= 1 {
        return Err(RANGE);
    }

    // SiYuan uses an empty slot for each column without a custom width.
    if let Some(group) = table["Properties"].get("colgroup") {
        let styles = group.as_str().ok_or(INVALID)?;
        if !styles.is_empty() {
            let mut slots = styles.split('|').collect::<Vec<_>>();
            if slots.len() != width {
                return Err(INVALID);
            }
            resize_column(&mut slots, column, insert, "");
            table["Properties"]["colgroup"] = json!(slots.join("|"));
        }
    }
    if let Some(aligns) = table.get_mut("TableAligns").and_then(Value::as_array_mut) {
        resize_column(aligns, column, insert, json!(0));
    }
    for (i, entry) in table["Children"]
        .as_array_mut()
        .ok_or(INVALID)?
        .iter_mut()
        .enumerate()
    {
        let row = row_node(entry, i);
        if let Some(aligns) = row.get_mut("TableAligns").and_then(Value::as_array_mut) {
            resize_column(aligns, column, insert, json!(0));
        }
        let cells = row["Children"].as_array_mut().ok_or(INVALID)?;
        resize_column(cells, column, insert, empty_cell(i == 0, column));
        blocks::touch(row, now)?;
    }
    Ok(())
}

pub fn apply(
    db: &rusqlite::Connection,
    root: &mut Value,
    edit: TableEdit,
    now: &str,
) -> Result<()> {
    apply_cached(db, root, edit, now, &mut None)
}

// Text and alignment commands never change the physical layout. Keep its
// validated spans for a subsequent structural command in the same batch.
pub(crate) struct Layout {
    index: usize,
    width: usize,
    spans: Vec<grid::Rect>,
}

pub(crate) fn apply_cached(
    db: &rusqlite::Connection,
    root: &mut Value,
    edit: TableEdit,
    now: &str,
    cache: &mut Option<Layout>,
) -> Result<()> {
    let previous = cache.take();
    let index = match edit {
        TableEdit::Create {
            index,
            rows,
            columns,
        } => {
            let nodes = root
                .get_mut("Children")
                .and_then(Value::as_array_mut)
                .ok_or(INVALID)?;
            if index > nodes.len() {
                return Err(RANGE);
            }
            nodes.insert(index, new_table(db, now, rows, columns)?);
            return Ok(());
        }
        TableEdit::InsertColumn { index, .. }
        | TableEdit::DeleteColumn { index, .. }
        | TableEdit::Merge { index, .. }
        | TableEdit::Split { index, .. }
        | TableEdit::Fragment { index, .. }
        | TableEdit::Cell { index, .. }
        | TableEdit::InsertRow { index, .. }
        | TableEdit::DeleteRow { index, .. }
        | TableEdit::Align { index, .. } => index,
    };
    let table = root
        .get_mut("Children")
        .and_then(|nodes| nodes.get_mut(index))
        .ok_or(RANGE)?;
    let (width, spans) = match previous {
        Some(layout) if index == layout.index => (layout.width, layout.spans),
        _ => validate(table)?,
    };
    let len = children(table)?.len();
    let fragment = match &edit {
        TableEdit::Fragment { fragment, .. } => Some(*fragment),
        _ => None,
    };
    if let TableEdit::Cell {
        row, column, text, ..
    }
    | TableEdit::Fragment {
        row, column, text, ..
    } = edit
    {
        if row >= len || column >= width {
            return Err(RANGE);
        }
        let parent = row_node(&mut table["Children"][row], row);
        let cell = &mut parent["Children"][column];
        if grid::hidden(cell) {
            return Err(RANGE);
        }
        text::replace(cell, fragment, text)?;
        blocks::touch(cell, now)?;
        blocks::touch(parent, now)?;
        *cache = Some(Layout {
            index,
            width,
            spans,
        });
        return blocks::touch(table, now);
    }

    if let TableEdit::Align { column, align, .. } = edit {
        if column >= width || align > 3 {
            return Err(RANGE);
        }
        if table["TableAligns"].is_null() {
            let aligns = children(&table["Children"][0]["Children"][0])?
                .iter()
                .map(|cell| cell["TableCellAlign"].as_u64().unwrap_or_default())
                .collect::<Vec<_>>();
            table["TableAligns"] = json!(aligns);
        }
        table["TableAligns"][column] = json!(align);
        for (i, entry) in table["Children"]
            .as_array_mut()
            .ok_or(INVALID)?
            .iter_mut()
            .enumerate()
        {
            let row = row_node(entry, i);
            if row["TableAligns"].is_array() {
                row["TableAligns"][column] = json!(align);
            }
            let cell = &mut row["Children"][column];
            metadata::detach_alignment(cell)?;
            cell["TableCellAlign"] = json!(align);
            blocks::touch(cell, now)?;
            blocks::touch(row, now)?;
        }
        *cache = Some(Layout {
            index,
            width,
            spans,
        });
        return blocks::touch(table, now);
    }

    // A geometry edit may discover an unsupported field late (for
    // example a hidden cell at the far edge). Publish it only as a unit.
    let original = table;
    let mut draft = original.clone();
    let table = &mut draft;
    match edit {
        TableEdit::Create { .. } | TableEdit::Cell { .. } | TableEdit::Fragment { .. } => {
            unreachable!()
        }
        TableEdit::Merge {
            row,
            column,
            rows,
            columns,
            ..
        } => grid::merge(
            table,
            width,
            &spans,
            grid::Rect {
                r: row,
                c: column,
                h: rows,
                w: columns,
            },
            now,
        )?,
        TableEdit::Split { row, column, .. } => grid::split(table, &spans, row, column, now)?,
        TableEdit::InsertColumn { column, .. } => {
            change_column(table, column, width, true, now)?;
            grid::stripe(table, &spans, false, column, true, now)?;
        }
        TableEdit::DeleteColumn { column, .. } => {
            if column >= width || width == 1 {
                return Err(RANGE);
            }
            grid::stripe(table, &spans, false, column, false, now)?;
            change_column(table, column, width, false, now)?;
        }
        TableEdit::InsertRow { row, .. } => {
            if row == 0 || row > len || (len + 1) * width > 50000 {
                return Err(RANGE);
            }
            let mut cells = vec![];
            for col in 0..width {
                let align = table["TableAligns"][col]
                    .as_u64()
                    .or_else(|| {
                        table["Children"][0]["Children"][0]["Children"][col]["TableCellAlign"]
                            .as_u64()
                    })
                    .unwrap_or_default();
                let mut cell = empty_cell(false, col);
                if align != 0 {
                    cell["TableCellAlign"] = json!(align);
                }
                cells.push(cell);
            }
            table["Children"].as_array_mut().ok_or(INVALID)?.insert(
                row,
                json!({"Type":"NodeTableRow","Data":"tr","Children":cells}),
            );
            grid::stripe(table, &spans, true, row, true, now)?;
        }
        TableEdit::DeleteRow { row, .. } => {
            if row == 0 || row >= len || len <= 2 {
                return Err(RANGE);
            }
            grid::stripe(table, &spans, true, row, false, now)?;
            table["Children"].as_array_mut().ok_or(INVALID)?.remove(row);
        }
        TableEdit::Align { .. } => unreachable!(),
    }
    validate(table)?;
    blocks::touch(table, now)?;
    *original = draft;
    Ok(())
}
