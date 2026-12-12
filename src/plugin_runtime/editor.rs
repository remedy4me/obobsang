//! Manual editor commands. The child receives only a copy of the selected
//! text. Window, path, offsets, revision and approval are owned by the host.
use super::{FAILURE, Invocation, Pending, STALE};
use crate::{Draft, Error, Result, Store, blocks, format, siyuan};
use serde::{Deserialize, Serialize};
use serde_json::json;
use std::{
    collections::HashMap,
    ops::Range,
    sync::Mutex,
    time::{Duration, Instant},
};

const UNSUPPORTED: Error = Error::Invalid("请选择普通正文或顶层段落、标题内的单个基础文字片段");
const INVALID: Error = Error::Invalid("选区或替换文本无效，最多 64 KiB，不能包含空字符");
const EXPIRED: Error = Error::Invalid("预览已过期，请重新选择并预览");
const LIMIT: usize = 65536;
const LIFETIME: Duration = Duration::from_secs(180);

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Selection {
    pub id: i64,
    pub revision: i64,
    pub path: Option<Vec<usize>>,
    pub start: usize,
    pub end: usize,
    pub text: String,
}
struct Grant {
    selection: Selection,
    name: String,
    token: String,
}
pub struct EditorInvocation {
    grant: Grant,
    worker: Invocation,
}
pub struct EditorResult {
    grant: Grant,
    pending: Pending,
}
struct Approval {
    grant: Grant,
    replacement: String,
    key: String,
    created: Instant,
}
#[derive(Default)]
pub struct Sessions(Mutex<HashMap<String, Approval>>);
#[derive(Serialize)]
pub struct Preview {
    pub messages: Vec<String>,
    pub replacement: Option<String>,
    pub receipt: Option<String>,
    pub discarded_data: bool,
}

fn normal(text: &str) -> String {
    text.replace("\r\n", "\n").replace('\r', "\n")
}
fn check(text: &str) -> Result<()> {
    if text.len() > LIMIT || text.contains(['\0', '\r']) {
        return Err(INVALID);
    }
    Ok(())
}
impl Selection {
    fn splice(
        &self,
        text: &str,
        range: Range<usize>,
        marked: bool,
        change: Option<&str>,
    ) -> Result<String> {
        let decode = |value: &str| {
            if marked {
                siyuan::decode_entities(value)
            } else {
                value.to_owned()
            }
        };
        if normal(&decode(&text[range.clone()])) != self.text {
            return Err(Error::Conflict);
        }
        let Some(change) = change else {
            return Ok(String::new());
        };
        let mut updated = text.to_owned();
        let replacement = if marked {
            siyuan::encode_mark(change)
        } else {
            change.to_owned()
        };
        updated.replace_range(range.clone(), &replacement);
        // Reject accidental entity or CRLF formation across either join.
        let expected = format!(
            "{}{}{}",
            normal(&decode(&text[..range.start])),
            change,
            normal(&decode(&text[range.end..]))
        );
        if normal(&decode(&updated)) != expected {
            return Err(INVALID);
        }
        Ok(updated)
    }

    // A dry run validates exactly the same target as the final write. The
    // caller owns the transaction and supplies a replacement only on apply.
    fn process(&self, db: &Store, change: Option<&str>) -> Result<i64> {
        let note = db.get(self.id)?;
        if note.trash || note.revision != self.revision {
            return Err(Error::Conflict);
        }
        if self.start > self.end || self.end - self.start != self.text.encode_utf16().count() {
            return Err(INVALID);
        }
        let Some(path) = &self.path else {
            if note.structured {
                return Err(UNSUPPORTED);
            }
            let from = format::boundary(&note.body, self.start, false)?;
            let to = format::boundary(&note.body, self.end, false)?;
            let body = self.splice(&note.body, from..to, false, change)?;
            if change.is_none() {
                return Ok(self.revision);
            }
            return db.write_revision(
                self.id,
                self.revision,
                Draft {
                    title: note.title,
                    body,
                },
                None,
            );
        };
        if !note.structured || !(1..=2).contains(&path.len()) {
            return Err(UNSUPPORTED);
        }
        let mut root = db.read_document(self.id, self.revision, false)?;
        let parent = root["Children"].get(path[0]).ok_or(UNSUPPORTED)?;
        if !matches!(
            parent["Type"].as_str(),
            Some("NodeParagraph" | "NodeHeading")
        ) || parent["Properties"]["fold"] == "1"
        {
            return Err(UNSUPPORTED);
        }
        let (raw, range, marked) = if path.len() == 1 {
            if !(parent["Children"].is_null()
                || parent["Children"].as_array().is_some_and(Vec::is_empty))
                || self.start != 0
                || self.end != 0
            {
                return Err(UNSUPPORTED);
            }
            ("", 0..0, false)
        } else {
            format::editor_text_span(
                parent["Children"].as_array().ok_or(UNSUPPORTED)?,
                path[1],
                self.start,
                self.end,
            )?
        };
        let updated = self.splice(raw, range, marked, change)?;
        if change.is_none() {
            return Ok(self.revision);
        }
        let now = blocks::stamp(&db.0)?;
        blocks::touch(&mut root, &now)?;
        let parent = &mut root["Children"][path[0]];
        blocks::touch(parent, &now)?;
        if path.len() == 1 {
            parent["Children"] = json!([{"Type":"NodeText","Data":updated}]);
        } else {
            let leaf = &mut parent["Children"][path[1]];
            leaf[if marked {
                "TextMarkTextContent"
            } else {
                "Data"
            }] = json!(updated);
        }
        let raw = serde_json::to_string(&root).map_err(|_| UNSUPPORTED)?;
        let (_, draft) = siyuan::parse(&raw)?;
        db.write_revision(self.id, self.revision, draft, Some(raw))
    }
}

impl Store {
    pub fn prepare_editor_command(
        &self,
        name: &str,
        token: &str,
        command: String,
        selection: Selection,
    ) -> Result<EditorInvocation> {
        check(&selection.text)?;
        selection.process(self, None)?;
        let mut worker = self.prepare_plugin_at(name, Some(command), token)?;
        worker.request.selection = Some(selection.text.clone());
        Ok(EditorInvocation {
            grant: Grant {
                selection,
                name: name.into(),
                token: token.into(),
            },
            worker,
        })
    }
}
impl EditorInvocation {
    pub fn run(self) -> Result<EditorResult> {
        Ok(EditorResult {
            grant: self.grant,
            pending: self.worker.run()?,
        })
    }
}

impl Sessions {
    pub fn preview(&self, db: &Store, window: &str, output: EditorResult) -> Result<Preview> {
        let EditorResult {
            grant,
            pending: Pending { origin, result },
        } = output;
        result.check(origin.command.as_deref())?;
        if origin.settings.is_some() || result.settings.is_some() || result.panel.is_some() {
            return Err(FAILURE);
        }
        if !result
            .commands
            .iter()
            .any(|c| c.editor && c.enabled && Some(&c.key) == origin.command.as_ref())
        {
            return Err(FAILURE);
        }
        if db.storage(&grant.name)?.token != grant.token {
            return Err(STALE);
        }
        grant.selection.process(db, None)?;
        let replacement = result.replacement.map(|s| normal(&s));
        let mut slots = self.0.lock().map_err(|_| EXPIRED)?;
        slots.remove(window);
        slots.retain(|_, a| a.created.elapsed() < LIFETIME);
        let mut receipt = None;
        if let Some(next) = &replacement {
            check(next)?;
            if next != &grant.selection.text {
                if slots.len() >= 64 {
                    return Err(Error::Invalid("插件预览窗口过多"));
                }
                let key = uuid::Uuid::new_v4().simple().to_string();
                receipt = Some(key.clone());
                slots.insert(
                    window.to_owned(),
                    Approval {
                        grant,
                        replacement: next.clone(),
                        key,
                        created: Instant::now(),
                    },
                );
            }
        }
        Ok(Preview {
            replacement,
            receipt,
            messages: result.messages,
            discarded_data: result.files != origin.original,
        })
    }
    fn take(&self, window: &str, receipt: &str) -> Result<Approval> {
        let mut slots = self.0.lock().map_err(|_| EXPIRED)?;
        if slots.get(window).is_none_or(|a| a.key != receipt) {
            return Err(EXPIRED);
        }
        slots.remove(window).ok_or(EXPIRED)
    }
    /// Closing a window revokes its most recent grant, even if the WebView
    /// did not get a chance to send the cancellation message.
    pub fn close(&self, window: &str) {
        if let Ok(mut slots) = self.0.lock() {
            slots.remove(window);
        }
    }

    pub fn cancel(&self, window: &str, receipt: &str) {
        let _ = self.take(window, receipt);
    }
    pub fn apply(&self, db: &Store, window: &str, id: i64, receipt: &str) -> Result<i64> {
        let approval = self.take(window, receipt)?;
        let grant = approval.grant;
        if id != grant.selection.id || approval.created.elapsed() >= LIFETIME {
            return Err(EXPIRED);
        }
        let tx =
            rusqlite::Transaction::new_unchecked(&db.0, rusqlite::TransactionBehavior::Immediate)?;
        if db.storage(&grant.name)?.token != grant.token {
            return Err(STALE);
        }
        let revision = grant.selection.process(db, Some(&approval.replacement))?;
        tx.commit()?;
        Ok(revision)
    }
}
