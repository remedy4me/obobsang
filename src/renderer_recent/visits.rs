use super::*;
use std::collections::BTreeSet;

impl RendererRecent {
    pub(super) fn visits(
        &self,
        notes: &Connection,
        db: &Connection,
        op: &str,
        args: &Value,
    ) -> Result<Value> {
        match op {
            "getRecentDocs" => {
                return self.list(notes, db, args["sortBy"].as_str().unwrap_or_default());
            }
            "clearRecentDocs" => {
                db.execute("DELETE FROM visits", [])?;
                return Ok(Value::Null);
            }
            _ => (),
        }
        let roots = if op == "batchUpdateRecentDocCloseTime" {
            if args["rootIDs"].is_null() {
                return Ok(Value::Null);
            }
            let ids = args["rootIDs"].as_array().ok_or(INVALID)?;
            if ids.len() > 2048 {
                return Err(TOO_LARGE);
            }
            ids.iter()
                .filter_map(Value::as_str)
                .collect::<BTreeSet<_>>()
        } else {
            BTreeSet::from([args["rootID"].as_str().unwrap_or_default()])
        };
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_secs() as i64;
        let open = op == "updateRecentDocOpenTime";
        let view = op == "updateRecentDocViewTime" || open;
        for root in roots {
            // SiYuan returns success but records nothing for unknown IDs.
            let Some(note) = resolve(notes, root, true)? else {
                continue;
            };
            db.execute("INSERT INTO visits(root,note,seen,opened,closed,seq)
            VALUES(?1,?2,?3,?4,?5,(SELECT coalesce(max(seq),0)+1 FROM visits))
            ON CONFLICT(root) DO UPDATE SET note=excluded.note,seq=excluded.seq,closed=excluded.closed,
              seen=CASE WHEN visits.note=excluded.note AND excluded.seen=0 THEN visits.seen ELSE excluded.seen END,
              opened=CASE WHEN visits.note=excluded.note AND excluded.opened=0 THEN visits.opened ELSE excluded.opened END",
                params![root,note,if view{now}else{0},if open{now}else{0},if view{0}else{now}])?;
        }
        db.execute("DELETE FROM visits WHERE root NOT IN (
            SELECT root FROM (SELECT root FROM visits WHERE seen>0 ORDER BY seen DESC,seq DESC LIMIT ?1)
            UNION SELECT root FROM (SELECT root FROM visits WHERE opened>0 ORDER BY opened DESC,seq DESC LIMIT ?1)
            UNION SELECT root FROM (SELECT root FROM visits WHERE closed>0 ORDER BY closed DESC,seq DESC LIMIT ?1)
        )",[self.limit])?;
        Ok(Value::Null)
    }
    fn list(&self, notes: &Connection, db: &Connection, sort: &str) -> Result<Value> {
        let mut result = Vec::new();
        let mut add = |root: &str, note: i64, times: [i64; 3]| -> Result<bool> {
            if resolve(notes, root, true)? != Some(note) {
                return Ok(false);
            }
            let mut stmt=notes.prepare_cached("SELECT n.title,json_extract(ltrim(n.structure,char(65279)),'$.Properties.icon'),b.source_path
                FROM notes n JOIN books b ON b.id=n.book WHERE n.id=? AND n.trash=0")?;
            let (title, icon, folder): (String, Option<String>, Option<String>) =
                stmt.query_row([note], |r| Ok((r.get(0)?, r.get(1).ok(), r.get(2)?)))?;
            if !self.box_docs && folder.as_deref() == Some(root) {
                return Ok(false);
            }
            let mut item = json!({"rootID":root});
            if !title.is_empty() {
                item["title"] = json!(title)
            }
            if let Some(icon) = icon.filter(|s| {
                s.len() <= 120
                    && s.split('-').all(|p| {
                        (1..=6).contains(&p.len())
                            && p.bytes().all(|b| b.is_ascii_hexdigit())
                            && u32::from_str_radix(p, 16)
                                .ok()
                                .and_then(char::from_u32)
                                .is_some()
                    })
            }) {
                item["icon"] = json!(icon);
            }
            for (name, time) in ["viewedAt", "openAt", "closedAt"].into_iter().zip(times) {
                if time > 0 {
                    item[name] = json!(time)
                }
            }
            result.push(item);
            Ok(result.len() >= self.limit as usize)
        };
        if matches!(sort, "created" | "updated") {
            // These modes use the document index, including documents never visited.
            let mut stmt=notes.prepare_cached("WITH docs AS (SELECT n.id,
              coalesce(n.source_id,json_extract(ltrim(n.structure,char(65279)),'$.ID')) root,
              CASE WHEN ?1 THEN coalesce(json_extract(ltrim(n.structure,char(65279)),'$.Properties.updated'),
                    strftime('%Y%m%d%H%M%S',n.updated,'unixepoch','localtime')) ELSE '' END changed
              FROM notes n WHERE n.structure IS NOT NULL AND n.trash=0)
              SELECT id,root FROM docs ORDER BY changed DESC,root DESC")?;
            let mut rows = stmt.query([sort == "updated"])?;
            while let Some(r) = rows.next()? {
                if let Some(root) = r.get::<_, Option<String>>(1)?
                    && add(&root, r.get(0)?, [0; 3])?
                {
                    break;
                }
            }
        } else {
            let column = match sort {
                "openAt" => "opened",
                "closedAt" => "closed",
                _ => "seen",
            };
            let mut stmt=db.prepare(&format!("SELECT root,note,seen,opened,closed FROM visits WHERE {column}>0 ORDER BY {column} DESC,seq DESC"))?;
            let mut rows = stmt.query([])?;
            while let Some(r) = rows.next()? {
                if add(
                    &r.get::<_, String>(0)?,
                    r.get(1)?,
                    [r.get(2)?, r.get(3)?, r.get(4)?],
                )? {
                    break;
                }
            }
        }
        Ok(Value::Array(result))
    }
}
