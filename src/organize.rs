use crate::{Error, Result, Store, blocks};
use rusqlite::{OptionalExtension, params};
use serde::Serialize;
use serde_json::{Value, json};

#[derive(Serialize, Debug)]
pub struct Marker {
    pub note: i64,
    pub title: String,
    pub block: String,
    pub label: String,
}

fn layout(pattern: &str, date: &str) -> Result<Vec<String>> {
    let mut path = String::new();
    let mut rest = pattern;
    while let Some((literal, tail)) = rest.split_once("{{") {
        path.push_str(literal);
        let (expr, after) = tail
            .split_once("}}")
            .ok_or(Error::Invalid("无效的日记路径"))?;
        let (left, fmt) = expr
            .split_once('"')
            .ok_or(Error::Invalid("暂不支持此日记模板"))?;
        if left.split_whitespace().collect::<String>() != "now|date" {
            return Err(Error::Invalid("暂不支持此日记函数"));
        }
        let fmt = fmt
            .trim_end()
            .strip_suffix('"')
            .ok_or(Error::Invalid("缺少日记日期格式"))?;
        if !matches!(
            fmt,
            "2006/01" | "2006-01" | "2006-01-02" | "20060102" | "2006" | "01" | "02" | "2006/01/02"
        ) {
            return Err(Error::Invalid("暂不支持此日记日期格式"));
        }
        path.push_str(
            &fmt.replace("2006", "Y")
                .replace("01", "M")
                .replace("02", "D")
                .replace("Y", &date[..4])
                .replace("M", &date[5..7])
                .replace("D", &date[8..]),
        );
        rest = after;
    }
    path.push_str(rest);
    let parts: Vec<_> = path
        .split('/')
        .filter(|s| !s.is_empty())
        .map(str::to_owned)
        .collect();
    if parts.is_empty()
        || parts.len() > 128
        || parts
            .iter()
            .any(|s| s == "." || s == ".." || s.contains(['\0', '{', '}']) || s.len() > 4096)
    {
        return Err(Error::Invalid("无效的日记目录"));
    }
    Ok(parts)
}

impl Store {
    pub fn daily(&self, book: i64, date: &str) -> Result<i64> {
        if date.len() != 10
            || !date.is_ascii()
            || !self
                .0
                .query_row("SELECT coalesce(date(?1,'+0 days')=?1,0)", [date], |r| {
                    r.get::<_, bool>(0)
                })?
        {
            return Err(Error::Invalid("请输入有效日期 YYYY-MM-DD"));
        }
        let tx = self.0.unchecked_transaction()?;
        let day = date.replace('-', "");
        let key = format!("custom-dailynote-{day}");
        let query = |sql: &str| -> Result<Vec<i64>> {
            let mut stmt = tx.prepare(sql)?;
            Ok(stmt
                .query_map(params![book, format!("$.Properties.{key}"), day], |r| {
                    r.get(0)
                })?
                .collect::<rusqlite::Result<_>>()?)
        };
        let matches = query(
            "SELECT id FROM notes WHERE book=? AND trash=0
      AND json_extract(ltrim(structure,char(65279)),?)=? LIMIT 2",
        )?;
        match matches.as_slice() {
            [id] => return Ok(*id),
            [] => (),
            _ => return Err(Error::Invalid("当天存在多份日记，请从目录选择")),
        }
        let config: Option<Vec<u8>> = tx
            .query_row(
                "SELECT coalesce(r.edited,r.data) FROM resources r JOIN books b ON b.workspace=r.workspace
       WHERE b.id=? AND r.path=b.source_path||'/.siyuan/conf.json'",
                [book],
                |r| r.get(0),
            )
            .optional()?;
        let conf = match config {
            Some(bytes) => {
                serde_json::from_slice(&bytes).map_err(|_| Error::Invalid("笔记本配置无效"))?
            }
            None => Value::Null,
        };
        if !conf["dailyNoteTarget"].is_null()
            || conf["dailyNoteTemplatePath"]
                .as_str()
                .is_some_and(|p| !p.is_empty())
        {
            return Err(Error::Invalid(
                "已配置自定义日记目标或正文模板，暂不自动创建",
            ));
        }
        let default = r#"/daily note/{{now | date "2006/01"}}/{{now | date "2006-01-02"}}"#;
        let parts = layout(conf["dailyNoteSavePath"].as_str().unwrap_or(default), date)?;
        let mut parent = None;
        let depth = parts.len();
        for (level, title) in parts.into_iter().enumerate() {
            let mut stmt = tx.prepare(
                "SELECT id FROM notes WHERE book=? AND parent IS ? AND title=? AND trash=0 LIMIT 2",
            )?;
            let found = stmt
                .query_map(params![book, parent, title], |r| r.get::<_, i64>(0))?
                .collect::<rusqlite::Result<Vec<_>>>()?;
            parent = Some(match found.as_slice() {
                [existing] => *existing,
                [] => {
                    tx.execute(
                        "INSERT INTO notes(book,parent,title,body) VALUES(?,?,?,'')",
                        params![book, parent, title],
                    )?;
                    let inserted = tx.last_insert_rowid();
                    // Path APIs require a native ID for each ancestor. Only
                    // materialize new empty parents; never convert existing
                    // plain-text notes or rewrite imported structures here.
                    if level + 1 < depth {
                        self.document(inserted, 1)?;
                    }
                    inserted
                }
                _ => return Err(Error::Invalid("存在同名日记路径，请先处理重复文档")),
            });
        }
        let id = parent.ok_or(Error::Invalid("日记目录为空"))?;
        let note = self.get(id)?;
        let mut root = self.document(id, note.revision)?;
        root["Properties"][key] = json!(day);
        blocks::touch(&mut root, &blocks::stamp(&tx)?)?;
        let raw = serde_json::to_string(&root).map_err(|_| Error::Invalid("日记写入失败"))?;
        self.write_revision(
            id,
            note.revision,
            crate::Draft {
                title: note.title,
                body: note.body,
            },
            Some(raw),
        )?;
        tx.commit()?;
        Ok(id)
    }

    pub fn markers(&self, book: Option<i64>, tags: bool) -> Result<Vec<Marker>> {
        if tags {
            return crate::tags::markers(&self.0, book);
        }
        let mut stmt = self.0.prepare(
            "SELECT id,title,structure FROM notes WHERE (?1 IS NULL OR book=?1) AND trash=0
             AND instr(structure,'bookmark')>0 ORDER BY updated DESC,id DESC",
        )?;
        let mut rows = stmt.query([book])?;
        let mut markers = Vec::new();
        while let Some(row) = rows.next()? {
            let raw: String = row.get(2)?;
            let root: Value = serde_json::from_str(raw.trim_start_matches('\u{feff}'))
                .map_err(|_| Error::Invalid("笔记结构无效"))?;
            let mut stack = vec![(&root, "")];
            while let Some((node, ancestor)) = stack.pop() {
                let block = node["ID"].as_str().unwrap_or(ancestor);
                let label = node["Properties"]["bookmark"].as_str();
                if let Some(label) = label.filter(|v| !v.is_empty()) {
                    markers.push(Marker {
                        note: row.get(0)?,
                        title: row.get(1)?,
                        block: block.into(),
                        label: crate::attributes::decode(label),
                    });
                }
                if let Some(children) = node["Children"].as_array() {
                    stack.extend(children.iter().rev().map(|child| (child, block)));
                }
            }
        }
        markers.sort_by(|a, b| a.label.cmp(&b.label));
        Ok(markers)
    }
}
