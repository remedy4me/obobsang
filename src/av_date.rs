//! SiYuan ValueDate stores absolute millisecond timestamps, even when
//! isNotTime hides the clock. Never reconstruct a timestamp from display text.
use super::{CellEdit, array, invalid, text};
use crate::{Error, Result, blocks};
use chrono::{DateTime, Datelike, Local, Utc};
use rusqlite::Connection;
use serde::Serialize;
use serde_json::{Value, json};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct DateCell {
    pub start: Option<i64>,
    pub end: Option<i64>,
    pub date_only: bool,
}

pub(super) const TIMESTAMP_RANGE: std::ops::RangeInclusive<i64> =
    -62_135_596_800_000..=253_402_300_799_999;

const INVALID: Error = Error::Invalid("日期必须为有效的毫秒时间戳，清空时请使用空值");
const UNSUPPORTED: Error = Error::Invalid("此日期配置或已有日期值暂不支持编辑");

fn local(ms: i64) -> Option<DateTime<Local>> {
    // Zero denotes an empty endpoint in ValueDate.FormatDate, even when
    // isNotEmpty is true. Keep the same 4-digit local years as the editor.
    if ms == 0 || !TIMESTAMP_RANGE.contains(&ms) {
        return None;
    }
    let utc = DateTime::<Utc>::from_timestamp_millis(ms)?;
    let date = utc.with_timezone(&Local);
    (1..=9999).contains(&date.year()).then_some(date)
}

fn validate(date: DateCell) -> Result<DateCell> {
    if date.start.is_none() && date.end.is_some() {
        return Err(Error::Invalid("请先设置开始日期"));
    }
    if let (Some(start), Some(end)) = (date.start, date.end)
        && end < start
    {
        return Err(Error::Invalid("结束日期不能早于开始日期"));
    }
    for ms in [date.start, date.end].into_iter().flatten() {
        local(ms).ok_or(INVALID)?;
    }
    Ok(date)
}

fn parse(raw: &str) -> Result<DateCell> {
    // Option fields would otherwise deserialize missing keys as None and
    // turn a partial payload into a request to erase an endpoint.
    crate::unique_json::check(raw).map_err(|_| INVALID)?;
    let data: Value = serde_json::from_str(raw).map_err(|_| INVALID)?;
    if data.as_object().is_none_or(|m| m.len() != 3) {
        return Err(INVALID);
    }
    let endpoint = |k: &str| match data.get(k) {
        Some(Value::Null) => Ok(None),
        Some(v) => v.as_i64().map(Some).ok_or(INVALID),
        None => Err(INVALID),
    };
    validate(DateCell {
        start: endpoint("start")?,
        end: endpoint("end")?,
        date_only: data["date_only"].as_bool().ok_or(INVALID)?,
    })
}

fn flag(data: &Value, field: &str, default: bool) -> Option<bool> {
    data.get(field).map_or(Some(default), Value::as_bool)
}

fn stored(value: &Value, number: &str, present: &str) -> Option<Option<i64>> {
    let ms = match value.get(number) {
        None | Some(Value::Null) => 0,
        Some(v) => v.as_i64()?,
    };
    if flag(value, present, false)? != (ms != 0) {
        return None;
    }
    Some((ms != 0).then_some(ms))
}

pub(super) fn supported_format(key: &Value) -> bool {
    key.get("dateFormat").is_none_or(|f| {
        matches!(
            f.as_str(),
            Some("" | "full" | "month-day-year" | "day-month-year" | "year-month-day")
        )
    })
}

pub(super) fn read(key: &Value, cell: &Value) -> Option<DateCell> {
    if key.get("renderTemplate").is_some_and(|t| t != "") {
        return None;
    }
    read_stored(key, cell)
}

// A display template affects presentation, not stored-value sort order.
pub(super) fn read_stored(key: &Value, cell: &Value) -> Option<DateCell> {
    if key["type"] != "date"
        || text(&key["id"]).is_empty()
        || !supported_format(key)
        || key.get("template").is_some_and(|t| t != "")
        || !(key["date"].is_null() || key["date"].is_object())
    {
        return None;
    }
    flag(&key["date"], "autoFillNow", false)?;
    let default_date_only = !flag(&key["date"], "fillSpecificTime", false)?;
    if !cell.is_null()
        && (cell["type"] != "date"
            || cell["keyID"] != key["id"]
            || text(&cell["id"]).is_empty()
            || text(&cell["blockID"]).is_empty()
            || flag(cell, "isDetached", false)?
            || flag(cell, "hasRenderTemplate", false)?
            || !text(&cell["renderedContent"]).is_empty()
            || ["createdAt", "updatedAt"]
                .iter()
                .any(|k| cell.get(*k).is_some_and(|v| !v.is_i64())))
    {
        return None;
    }
    let value = &cell["date"];
    if !value.is_null() && !value.is_object()
        || value
            .get("formattedContent")
            .is_some_and(|v| !v.is_string())
    {
        return None;
    }
    let start = stored(value, "content", "isNotEmpty")?;
    let end = stored(value, "content2", "isNotEmpty2")?;
    // Some older pickers leave a dormant second timestamp when the range
    // is disabled. A three-field edit cannot preserve that hidden state.
    if flag(value, "hasEndDate", false)? != end.is_some() {
        return None;
    }
    let date_only = flag(value, "isNotTime", start.is_none() && default_date_only)?;
    validate(DateCell {
        start,
        end,
        date_only,
    })
    .ok()
}

pub(super) fn formatted(key: &Value, date: DateCell) -> Option<String> {
    let Some(start) = date.start else {
        return Some(String::new());
    };
    let format = match text(&key["dateFormat"]) {
        "month-day-year" => "%m/%d/%Y",
        "day-month-year" => "%d/%m/%Y",
        "year-month-day" => "%Y/%m/%d",
        "full" => "%-Y年%-m月%-d日",
        _ => "%Y-%m-%d",
    };
    let stamp = |ms| {
        let dt = local(ms)?;
        let mut out = dt.format(format).to_string();
        if !date.date_only {
            out.push_str(&dt.format(" %H:%M").to_string());
        }
        Some(out)
    };
    let mut out = stamp(start)?;
    if let Some(end) = date.end {
        out.push_str(" → ");
        out.push_str(&stamp(end)?);
    }
    Some(out)
}

pub(super) fn display(key: &Value, cell: &Value) -> String {
    let value = &cell["date"];
    if value["isNotEmpty"] != true || value["content"].as_i64().unwrap_or(0) == 0 {
        return String::new();
    }
    let cached = text(&value["formattedContent"]);
    if !supported_format(key) && !cached.is_empty() {
        return cached.to_owned();
    }
    // Even for read-only values, display the active endpoint(s) only.
    let date = DateCell {
        start: value["content"].as_i64().filter(|n| *n != 0),
        end: if value["hasEndDate"] == true && value["isNotEmpty2"] == true {
            value["content2"].as_i64().filter(|n| *n != 0)
        } else {
            None
        },
        date_only: value["isNotTime"] == true,
    };
    formatted(key, date).unwrap_or_else(|| cached.to_owned())
}

// Like the choice writer, update the staged AV once all cell checks pass.
// The parent saves all columns and affected groups with one revision check.
pub(super) fn apply(db: &Connection, doc: &mut Value, edit: &CellEdit, now: i64) -> Result<bool> {
    let fields = doc["keyValues"].as_array().ok_or_else(invalid)?;
    let column = fields
        .iter()
        .position(|f| f["key"]["id"] == edit.column)
        .ok_or_else(invalid)?;
    let field = &fields[column];
    let key = &field["key"];
    if key["type"] != "date" {
        return Ok(false);
    }
    if !matches!(doc["spec"].as_u64(), Some(1..=17)) {
        return Err(UNSUPPORTED);
    }
    let mut primary = fields.iter().filter(|f| f["key"]["type"] == "block");
    let rows = primary.next().ok_or_else(invalid)?;
    if primary.next().is_some()
        || !array(&rows["values"])
            .iter()
            .any(|v| v["blockID"] == edit.row && v["type"] == "block" && v["block"].is_object())
    {
        return Err(Error::Invalid("数据库主键行缺失或不明确"));
    }

    let values = array(&field["values"]);
    let position = values.iter().position(|v| v["blockID"] == edit.row);
    let old = position.map_or(&Value::Null, |i| &values[i]);
    read(key, old).ok_or(UNSUPPORTED)?;
    let date = parse(&edit.text)?;
    let mut cell = if position.is_some() {
        old.clone()
    } else {
        if date.start.is_none() {
            return Ok(true);
        }
        let id = blocks::new_id(db, &blocks::stamp(db)?)?;
        json!({"id":id,"keyID":edit.column,"blockID":edit.row,"type":"date","createdAt":now})
    };
    if fields
        .iter()
        .flat_map(|f| array(&f["values"]))
        .filter(|v| v["id"] == cell["id"])
        .count()
        != usize::from(position.is_some())
    {
        return Err(Error::Invalid("数据库单元格 ID 重复"));
    }
    let updated = if cell["createdAt"] == now {
        now.checked_add(1000).ok_or_else(invalid)?
    } else {
        now
    };
    cell["updatedAt"] = json!(updated);
    let value = &mut cell["date"];
    value["content"] = json!(date.start.unwrap_or(0));
    value["isNotEmpty"] = json!(date.start.is_some());
    value["hasEndDate"] = json!(date.end.is_some());
    value["isNotTime"] = json!(date.date_only);
    value["content2"] = json!(date.end.unwrap_or(0));
    value["isNotEmpty2"] = json!(date.end.is_some());
    value["formattedContent"] = json!(formatted(key, date).ok_or(INVALID)?);

    let values = &mut doc["keyValues"][column]["values"];
    if values.is_null() {
        *values = json!([]);
    }
    let values = values.as_array_mut().ok_or_else(invalid)?;
    if let Some(i) = position {
        values[i] = cell;
    } else {
        values.push(cell);
    }
    Ok(true)
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::TimeZone;

    fn at(day: u32) -> i64 {
        Local
            .with_ymd_and_hms(2026, 3, day, 13, 25, 59)
            .single()
            .unwrap()
            .timestamp_millis()
            + 999
    }

    fn cell() -> Value {
        json!({"id":"v","blockID":"r","keyID":"d","type":"date","date":{
            "isNotEmpty":true,"content":at(7),"isNotTime":false,"hasEndDate":true,
            "isNotEmpty2":true,"content2":at(11),"formattedContent":"stale"}})
    }

    #[test]
    fn the_full_edit_object_is_required() {
        for raw in [
            r#"{}"#,
            r#"[null,null,true]"#,
            r#"{"start":1,"end":null}"#,
            r#"{"start":null,"date_only":false}"#,
            r#"{"end":null,"start":1,"date_only":true,"extra":0}"#,
            r#"{"end":null,"start":2,"start":1,"date_only":false}"#,
            r#"{"end":null,"start":1,"date_only":"true"}"#,
            r#"{"end":2,"start":null,"date_only":false}"#,
            r#"{"end":2,"start":3,"date_only":true}"#,
            r#"{"end":null,"start":"2026/03/07","date_only":true}"#,
            r#"{"end":null,"start":1.0,"date_only":true}"#,
        ] {
            assert!(parse(raw).is_err(), "{raw}");
        }
        for invalid in [i64::MIN, i64::MAX, 0, -62199000000000, 253410000000000] {
            let request = json!({"start":invalid,"end":null,"date_only":false});
            assert!(parse(&request.to_string()).is_err(), "{request}");
        }
        assert_eq!(
            parse(r#"{"start":-1,"end":-1,"date_only":true}"#)
                .unwrap()
                .end,
            Some(-1)
        );
        assert_eq!(
            parse(r#"{"start":null,"end":null,"date_only":false}"#)
                .unwrap()
                .start,
            None
        );
    }

    #[test]
    fn local_formats_use_the_timestamp_not_the_persisted_string() {
        let mut key = json!({"type":"date","id":"d"});
        let mut v = cell();
        assert_eq!(display(&key, &v), "2026-03-07 13:25 → 2026-03-11 13:25");
        for (format, expected) in [
            ("full", "2026年3月7日 13:25 → 2026年3月11日 13:25"),
            ("month-day-year", "03/07/2026 13:25 → 03/11/2026 13:25"),
            ("day-month-year", "07/03/2026 13:25 → 11/03/2026 13:25"),
            ("year-month-day", "2026/03/07 13:25 → 2026/03/11 13:25"),
        ] {
            key["dateFormat"] = json!(format);
            assert_eq!(display(&key, &v), expected);
        }
        v["date"]["isNotTime"] = json!(true);
        assert_eq!(display(&key, &v), "2026/03/07 → 2026/03/11");
        assert_eq!(
            read(&key, &v),
            Some(DateCell {
                start: Some(at(7)),
                end: Some(at(11)),
                date_only: true
            })
        );
    }

    #[test]
    fn missing_values_follow_field_defaults_but_hidden_ranges_are_not_overwritten() {
        let mut key = json!({"type":"date","id":"d"});
        let empty = DateCell {
            start: None,
            end: None,
            date_only: true,
        };
        assert_eq!(read(&key, &Value::Null), Some(empty));
        key["date"] = json!({"fillSpecificTime":true});
        assert_eq!(
            read(&key, &Value::Null),
            Some(DateCell {
                date_only: false,
                ..empty
            })
        );
        for (path, bad) in [
            ("/keyID", json!("other")),
            ("/date", json!([])),
            ("/date/isNotTime", json!("false")),
            ("/date/isNotEmpty", json!(false)),
            ("/date/hasEndDate", json!(false)),
            ("/date/content2", json!(0)),
            ("/date/isNotEmpty2", json!(false)),
            ("/date/content2", json!(at(6))),
        ] {
            let mut v = cell();
            *v.pointer_mut(path).unwrap() = bad;
            assert!(read(&key, &v).is_none(), "{path}");
        }
        key["dateFormat"] = json!("lunar");
        assert!(read(&key, &cell()).is_none());
        assert_eq!(display(&key, &cell()), "stale");
    }

    #[test]
    fn inactive_timestamps_never_leak_or_get_erased_by_an_edit() {
        let db = Connection::open_in_memory().unwrap();
        let key = json!({"type":"date","id":"d"});
        let edit = CellEdit {
            row: "r".into(),
            column: "d".into(),
            text: json!({"start":null,"end":null,"date_only":true}).to_string(),
        };
        for flag in [Some(json!(false)), Some(Value::Null), None] {
            let mut v = cell();
            if let Some(flag) = flag {
                v["date"]["isNotEmpty"] = flag;
            } else {
                v["date"].as_object_mut().unwrap().remove("isNotEmpty");
            }
            assert_eq!(display(&key, &v), "");
            assert!(read(&key, &v).is_none());
            let mut doc = json!({"spec":8,"keyValues":[
                {"key":{"type":"block","id":"title"},"values":[{"type":"block","blockID":"r","block":{}}]},
                {"key":key,"values":[v]}
            ]});
            assert!(apply(&db, &mut doc, &edit, 20).is_err());
            assert_eq!(doc["keyValues"][1]["values"][0], v);
        }
    }

    #[test]
    fn clearing_keeps_identity_and_extensions_but_avoids_creating_sparse_values() {
        let db = Connection::open_in_memory().unwrap();
        let mut doc = json!({"spec":3,"keyValues":[
            {"key":{"type":"block","id":"title"},"values":[{"type":"block","blockID":"r","block":{}}]},
            {"key":{"type":"date","id":"d"},"values":null}
        ]});
        let mut edit = CellEdit {
            row: "r".into(),
            column: "d".into(),
            text: json!({"start":null,"end":null,"date_only":true}).to_string(),
        };
        let empty = edit.text.clone();
        assert!(apply(&db, &mut doc, &edit, 10).unwrap());
        assert!(doc["keyValues"][1]["values"].is_null());
        edit.text = json!({"start":at(7),"end":null,"date_only":true}).to_string();
        apply(&db, &mut doc, &edit, 20).unwrap();
        let v = &mut doc["keyValues"][1]["values"][0];
        let id = v["id"].clone();
        assert_eq!(v["date"]["content"], at(7));
        assert_eq!(v["date"]["formattedContent"], "2026-03-07");
        assert_eq!(v["updatedAt"], 1020);
        v["date"]["extension"] = json!({"keep":true});
        edit.text = empty;
        apply(&db, &mut doc, &edit, 30).unwrap();
        let v = &doc["keyValues"][1]["values"][0];
        assert_eq!(v["id"], id);
        assert_eq!(v["createdAt"], 20);
        assert_eq!(
            v["date"],
            json!({"content":0,"isNotEmpty":false,"hasEndDate":false,"content2":0,"isNotEmpty2":false,
            "isNotTime":true,"formattedContent":"","extension":{"keep":true}})
        );
    }
}
