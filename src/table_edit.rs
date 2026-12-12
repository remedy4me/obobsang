//! Editing of rectangular, plain-text Lute tables.
use crate::{Error, Result, blocks};
use serde::Deserialize;
use serde_json::{Value, json};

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

const INVALID: Error = Error::Invalid("仅可编辑带单行表头、无合并及富文本的普通表格");
const RANGE: Error = Error::Invalid("表格行列位置或对齐方式无效");

fn plain(node: &Value, kind: &str) -> Result<()> {
    if node["Type"] != kind
        || node.as_object().is_none_or(|fields| {
            fields.keys().any(|k| {
                k.eq_ignore_ascii_case("TableCellRich")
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
                "custom-sy-table-rich" | "rowspan" | "colspan" | "align" => return Err(INVALID),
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

fn validate(table: &Value) -> Result<usize> {
    plain(table, "NodeTable")?;
    let rows = children(table)?;
    let head = rows.first().ok_or(INVALID)?;
    plain(head, "NodeTableHead")?;
    let [header] = children(head)? else {
        return Err(INVALID);
    };
    let width = children(header)?.len();
    if !(1..=256).contains(&width) || width * rows.len() > 50000 {
        return Err(INVALID);
    }
    check_aligns(table, width)?;
    for (i, row) in std::iter::once(header).chain(&rows[1..]).enumerate() {
        plain(row, "NodeTableRow")?;
        check_aligns(row, width)?;
        let cells = children(row)?;
        if cells.len() != width {
            return Err(INVALID);
        }
        for cell in cells {
            plain(cell, "NodeTableCell")?;
            let tag = if i == 0 { "th" } else { "td" };
            if !cell["Data"].is_null() && cell["Data"] != tag
                || !cell["TableCellAlign"].is_null()
                    && !matches!(cell["TableCellAlign"].as_u64(), Some(0..=3))
            {
                return Err(INVALID);
            }
            match children(cell)? {
                [] => (),
                [leaf] => {
                    plain(leaf, "NodeText")?;
                    if !children(leaf)?.is_empty()
                        || !leaf["Data"].is_null()
                            && leaf["Data"]
                                .as_str()
                                .is_none_or(|s| s.contains(['\0', '\r', '\n']))
                    {
                        return Err(INVALID);
                    }
                }
                _ => return Err(INVALID),
            }
        }
    }
    Ok(width)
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

// Consecutive cell writes cannot change the table shape or introduce
// non-plain content. Scan a large table only once per run of such writes.
pub(crate) fn apply_cached(
    db: &rusqlite::Connection,
    root: &mut Value,
    edit: TableEdit,
    now: &str,
    cache: &mut Option<(usize, usize)>,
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
        | TableEdit::Cell { index, .. }
        | TableEdit::InsertRow { index, .. }
        | TableEdit::DeleteRow { index, .. }
        | TableEdit::Align { index, .. } => index,
    };
    let table = root
        .get_mut("Children")
        .and_then(|nodes| nodes.get_mut(index))
        .ok_or(RANGE)?;
    let width = match previous {
        Some((last, width)) if index == last => width,
        _ => validate(table)?,
    };
    let len = children(table)?.len();
    match edit {
        TableEdit::Create { .. } => unreachable!(),
        TableEdit::InsertColumn { column, .. } => change_column(table, column, width, true, now)?,
        TableEdit::DeleteColumn { column, .. } => change_column(table, column, width, false, now)?,
        TableEdit::Cell {
            row, column, text, ..
        } => {
            *cache = Some((index, width));
            if row >= len || column >= width {
                return Err(RANGE);
            }
            if text.contains(['\0', '\r', '\n']) || text.len() > 1024 * 1024 {
                return Err(Error::Invalid("单元格只支持单行文本，最多 1 MiB"));
            }
            let parent = row_node(&mut table["Children"][row], row);
            let cell = &mut parent["Children"][column];
            if children(cell)?.is_empty() {
                if !text.is_empty() {
                    cell["Children"] = json!([{"Type":"NodeText","Data":text}]);
                }
            } else {
                cell["Children"][0]["Data"] = json!(text);
            }
            blocks::touch(cell, now)?;
            blocks::touch(parent, now)?;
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
        }
        TableEdit::DeleteRow { row, .. } => {
            if row == 0 || row >= len || len <= 2 {
                return Err(RANGE);
            }
            table["Children"].as_array_mut().ok_or(INVALID)?.remove(row);
        }
        TableEdit::Align { column, align, .. } => {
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
                cell["TableCellAlign"] = json!(align);
                blocks::touch(cell, now)?;
                blocks::touch(row, now)?;
            }
        }
    }
    blocks::touch(table, now)
}
