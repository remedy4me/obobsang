//! AV templates see the stored value even when that field has a display
//! template. Expose typed scalars, never a generic JSON/file/SQL accessor.
use super::{Cells, INVALID, LIMIT, Projection};
use crate::{
    Error, Result,
    av::{array, links::Links, text},
    templates::formula::{self, Reference, Value as V},
};
use chrono::{Local, NaiveDateTime};
use rusqlite::Connection;
use serde_json::Value;

const UNKNOWN: Error = Error::Invalid("模板引用了不存在的字段，请检查名称或 ID");
const AMBIGUOUS: Error = Error::Invalid("字段名或内置变量有歧义，请使用字段 ID");
const UNSUPPORTED: Error = Error::Invalid("此字段类型或原始属性暂不支持在模板中读取");

pub(super) struct Input<'a> {
    pub key: &'a Value,
    pub id: &'a str,
    kind: &'a str,
    mode: Mode,
    member: String,
}
#[derive(Clone, Copy)]
enum Mode {
    Value,
    End,
    Joined,
    Raw,
    Identifier,
    Created,
    Updated,
    EntryCreated,
    EntryUpdated,
}

impl<'a> Input<'a> {
    pub fn uses_name(&self) -> bool {
        matches!(
            self.mode,
            Mode::Value | Mode::Raw | Mode::End | Mode::Joined
        )
    }

    pub fn resolve(fields: &'a [Value], r: &Reference) -> Result<Self> {
        let mut found = None;
        for f in fields {
            let k = &f["key"];
            let id = text(&k["id"]);
            let name = text(&k["name"]);
            let kind = text(&k["type"]);
            if !r.id && r.raw && name.strip_suffix("_raw") == Some(&r.name) {
                return Err(AMBIGUOUS);
            }
            let identifier = if r.id { id } else { name };
            let mode = if identifier == r.name {
                if r.raw { Mode::Raw } else { Mode::Value }
            } else if r.id || r.raw {
                continue;
            } else if kind == "date" && r.name.strip_suffix("_end") == Some(name) {
                Mode::End
            } else if kind == "mSelect" && r.name.strip_suffix("_str") == Some(name) {
                Mode::Joined
            } else if kind == "block" {
                match r.name.as_str() {
                    "entryCreated" => Mode::EntryCreated,
                    "entryUpdated" => Mode::EntryUpdated,
                    "id" => Mode::Identifier,
                    "created" => Mode::Created,
                    "updated" => Mode::Updated,
                    _ => continue,
                }
            } else {
                continue;
            };
            if found.is_some() {
                return Err(AMBIGUOUS);
            }
            found = Some(Self {
                key: k,
                id,
                kind,
                mode,
                member: r.member.clone(),
            });
        }
        let result = found.ok_or(UNKNOWN)?;
        if matches!(result.mode, Mode::Raw) {
            result.raw(&Value::Null, None, "")?;
        } else if !matches!(
            result.kind,
            "template"
                | "text"
                | "block"
                | "url"
                | "phone"
                | "email"
                | "checkbox"
                | "number"
                | "date"
                | "select"
                | "mSelect"
                | "relation"
        ) {
            return Err(UNSUPPORTED);
        }
        Ok(result)
    }
    fn raw(&self, cell: &Value, computed: Option<&str>, row: &str) -> Result<V> {
        let field = &cell[self.kind];
        Ok(match (self.kind, self.member.as_str()) {
            (_, "KeyID") => string(self.id)?,
            (_, "BlockID") => string(row)?,
            (_, "Type") => string(self.kind)?,
            (_, "IsDetached") => V::Bool(cell["isDetached"] == true),
            (_, "HasRenderTemplate") => V::Bool(false),
            (_, "RenderedContent") => V::Text(String::new()),
            ("number", "Number.Content") => V::Decimal(field["content"].as_f64().unwrap_or(0.)),
            ("number", "Number.IsNotEmpty") | ("date", "Date.IsNotEmpty") => {
                V::Bool(field["isNotEmpty"] == true)
            }
            ("date", "Date.IsNotEmpty2") => V::Bool(field["isNotEmpty2"] == true),
            ("date", "Date.HasEndDate") => V::Bool(field["hasEndDate"] == true),
            ("date", "Date.IsNotTime") => V::Bool(field["isNotTime"] == true),
            ("date", "Date.Content") => V::Int(field["content"].as_i64().unwrap_or(0)),
            ("date", "Date.Content2") => V::Int(field["content2"].as_i64().unwrap_or(0)),
            ("checkbox", "Checkbox.Checked") => V::Bool(field["checked"] == true),
            ("block", "Block.ID") => string(text(&field["id"]))?,
            ("block", "Block.Created") => V::Int(field["created"].as_i64().unwrap_or(0)),
            ("block", "Block.Updated") => V::Int(field["updated"].as_i64().unwrap_or(0)),
            ("template", "Template.Content") => string(computed.unwrap_or(""))?,
            ("text", "Text.Content")
            | ("block", "Block.Content")
            | ("phone", "Phone.Content")
            | ("email", "Email.Content")
            | ("url", "URL.Content") => string(text(&field["content"]))?,
            _ => return Err(UNSUPPORTED),
        })
    }
    pub fn read(
        &self,
        db: &Connection,
        row: &str,
        cells: &Cells,
        projection: &Projection,
        links: &Links,
    ) -> Result<V> {
        let cell = cells.get(&(self.id, row)).copied().unwrap_or(&Value::Null);
        let value = &cell[self.kind];
        let computed = projection.get(self.id, row);
        let identifier = value["id"]
            .as_str()
            .filter(|id| !id.is_empty())
            .unwrap_or(row);
        let result = match self.mode {
            Mode::Raw => return self.raw(cell, computed, row),
            Mode::Identifier => string(identifier)?,
            Mode::Created => {
                let stamp = NaiveDateTime::parse_from_str(
                    identifier.get(..14).ok_or(INVALID)?,
                    "%Y%m%d%H%M%S",
                )
                .map_err(|_| INVALID)?;
                V::Time(
                    stamp
                        .and_local_timezone(Local)
                        .single()
                        .ok_or(INVALID)?
                        .timestamp(),
                )
            }
            Mode::Updated | Mode::EntryUpdated => time(&value["updated"])?,
            Mode::EntryCreated => time(&value["created"])?,
            Mode::End => {
                if value["isNotEmpty2"] == true {
                    time(&value["content2"])?
                } else {
                    V::Missing
                }
            }
            Mode::Joined | Mode::Value => match self.kind {
                "template" => string(computed.ok_or(INVALID)?.trim())?,
                "number" => {
                    if value["isNotEmpty"] == true {
                        V::Decimal(value["content"].as_f64().ok_or(INVALID)?)
                    } else {
                        V::Missing
                    }
                }
                "date" => {
                    if value["isNotEmpty"] == true {
                        time(&value["content"])?
                    } else {
                        V::Missing
                    }
                }
                "checkbox" => string(if value["checked"] == true { "√" } else { "" })?,
                "select" => string(text(&cell["mSelect"][0]["content"]))?,
                "mSelect" => strings(
                    array(&cell["mSelect"])
                        .iter()
                        .map(|opt| text(&opt["content"])),
                    matches!(self.mode, Mode::Joined),
                )?,
                "relation" => {
                    let dest = text(&self.key["relation"]["avID"]);
                    let ids = array(&value["blockIDs"]);
                    if ids.is_empty() {
                        V::Missing
                    } else {
                        if ids.len() > 1024 {
                            return Err(LIMIT);
                        }
                        let labels = ids
                            .iter()
                            .map(|id| {
                                links
                                    .exact_label(dest, text(id))
                                    .map(str::trim)
                                    .ok_or(Error::Invalid("关联目标缺失，无法计算模板"))
                            })
                            .collect::<Result<Vec<_>>>()?;
                        strings(labels.into_iter(), false)?
                    }
                }
                _ => string(text(&value["content"]).trim())?,
            },
        };
        if self.member.is_empty() {
            Ok(result)
        } else {
            formula::method(db, &result, &self.member)
        }
    }
}
fn string(value: &str) -> Result<V> {
    if value.len() > 65536 {
        return Err(LIMIT);
    }
    Ok(V::Text(value.into()))
}
fn strings<'a>(parts: impl Iterator<Item = &'a str>, joined: bool) -> Result<V> {
    let mut text = Vec::new();
    let mut total = 0;
    for part in parts {
        total += part.len() + 1;
        if total > 65536 || text.len() >= 1024 {
            return Err(LIMIT);
        }
        text.push(part)
    }
    if joined {
        Ok(V::Text(text.join(" ")))
    } else {
        Ok(V::List(
            text.into_iter().map(string).collect::<Result<_>>()?,
        ))
    }
}
fn time(ms: &Value) -> Result<V> {
    let ms = ms.as_i64().ok_or(INVALID)?;
    if !crate::av::date::TIMESTAMP_RANGE.contains(&ms) {
        return Err(INVALID);
    }
    Ok(V::Time(ms.div_euclid(1000)))
}
