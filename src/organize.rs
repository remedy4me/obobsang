use crate::{Error, Result, Store, blocks};
use rusqlite::params;
use serde::Serialize;
use serde_json::{Value, json};

#[derive(Serialize, Debug)]
pub struct Marker {
    pub note: i64,
    pub title: String,
    pub block: String,
    pub label: String,
}

impl Store {
    pub fn daily(&self, book: i64, date: &str) -> Result<i64> {
        if date.len() != 10
            || date.starts_with("0000-")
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
        let clock: i64 = tx.query_row("SELECT unixepoch(?1,'utc')", [date], |r| r.get(0))?;
        let id = self.daily_at(&tx, book, clock, &day, false)?;
        tx.commit()?;
        Ok(id)
    }

    pub(crate) fn daily_at(
        &self,
        tx: &rusqlite::Connection,
        book: i64,
        clock: i64,
        day: &str,
        renderer: bool,
    ) -> Result<i64> {
        let key = format!("custom-dailynote-{day}");
        let folder: String =
            tx.query_row("SELECT source_path FROM books WHERE id=?", [book], |r| {
                r.get(0)
            })?;
        let plan = crate::templates::daily::plan(tx, book, &folder, clock)?;
        let parts = plan.parts;
        let mut created = false;
        let mut parent = None;
        let depth = parts.len();
        if renderer && depth > 7 {
            return Err(Error::Invalid("日记路径层级过深"));
        }
        for (level, title) in parts.into_iter().enumerate() {
            let mut stmt = tx.prepare(
                "SELECT id FROM notes WHERE book=? AND parent IS ? AND title=? AND trash=0 LIMIT 2",
            )?;
            let found = stmt
                .query_map(params![book, parent, title], |r| r.get::<_, i64>(0))?
                .collect::<rusqlite::Result<Vec<_>>>()?;
            parent = Some(match found.as_slice() {
                [existing] => {
                    if renderer {
                        let root = crate::api::write::renderer_nav::ordinary(tx, *existing)?;
                        if root["Properties"][&key] == day && level + 1 == depth {
                            return Ok(*existing);
                        }
                    }
                    *existing
                }
                [] => {
                    if level + 1 < depth && plan.require_parents {
                        return Err(Error::Invalid("日记目标的父文档不存在"));
                    }
                    if level + 1 == depth {
                        created = true;
                    }
                    tx.execute(
                        "INSERT INTO main.notes(book,parent,title,body) VALUES(?,?,?,'')",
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
        // Only a newly created leaf receives the template. When the path
        // already exists SiYuan stamps the day but leaves its body intact.
        let stamp = blocks::stamp(tx)?;
        if created {
            let path = match &plan.template {
                Value::Null => "",
                Value::String(s) => s.trim(),
                _ => return Err(Error::Invalid("日记正文模板路径无效")),
            };
            if !path.is_empty() {
                let md = crate::templates::daily_body(tx, book, id, path, clock)?;
                crate::md_import::set_markdown(tx, &mut root, &stamp, &md)?;
            }
        }
        root["Properties"][key] = json!(day);
        blocks::touch(&mut root, &stamp)?;
        let raw = serde_json::to_string(&root).map_err(|_| Error::Invalid("日记写入失败"))?;
        let (_, mut draft) = crate::siyuan::parse(&raw)?;
        if !created {
            draft.body = note.body;
        }
        draft.title = note.title;
        self.write_revision(id, note.revision, draft, Some(raw))?;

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
