//! One-shot plugin UI invocations. A worker emits bounded data, not code
//! or markup. Only the parent can issue an installation-bound write receipt.
use super::{FAILURE, Invocation, Pending, STALE};
use crate::{
    Error, Result, Store,
    plugin_data::{Files, Storage},
};
use serde::{Deserialize, Serialize};
use std::{
    collections::HashMap,
    sync::Mutex,
    time::{Duration, Instant},
};

const INVALID: Error = Error::Invalid("插件入口或面板不受支持，或内容超出限制");
const EXPIRED: Error = Error::Invalid("插件面板确认已失效，请重新加载入口");
const AGE: Duration = Duration::from_secs(120);
const MAX_STEPS: usize = 8;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Kind {
    Home,
    Menu,
    Dock,
    Tab,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Role {
    Top,
    Context,
    Dock,
    Item,
    Separator,
    Heading,
    Text,
    Button,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Row {
    pub role: Role,
    pub text: String,
    pub enabled: bool,
    pub depth: u8,
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Screen {
    pub entries: Vec<Row>,
    pub kind: Kind,
    pub title: String,
    pub rows: Vec<Row>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Step {
    pub screen: Screen,
    pub index: usize,
}

fn clean(text: &str, max: usize, multiline: bool) -> bool {
    text.len() <= max
        && !text.chars().any(|c| {
            matches!(c,'\u{202a}'..='\u{202e}'|'\u{2066}'..='\u{2069}')
                || (c.is_control() && !(multiline && matches!(c, '\n' | '\r' | '\t')))
        })
}
impl Screen {
    pub(super) fn validate(&self) -> Result<()> {
        if self.entries.len() > 24
            || self.rows.len() > 96
            || !clean(&self.title, 512, false)
            || (self.kind == Kind::Home && (!self.rows.is_empty() || !self.title.is_empty()))
            || (self.kind != Kind::Home && self.title.trim().is_empty())
            || serde_json::to_vec(self).map_err(|_| INVALID)?.len() > 64 * 1024
        {
            return Err(INVALID);
        }
        for row in &self.entries {
            if !matches!(row.role, Role::Top | Role::Context | Role::Dock)
                || row.depth != 0
                || !clean(&row.text, 256, false)
                || row.text.trim().is_empty()
            {
                return Err(INVALID);
            }
        }
        for row in &self.rows {
            let allowed = match self.kind {
                Kind::Home => false,
                Kind::Menu => matches!(row.role, Role::Heading | Role::Item | Role::Separator),
                Kind::Dock | Kind::Tab => matches!(
                    row.role,
                    Role::Heading | Role::Text | Role::Button | Role::Separator
                ),
            };
            let paragraph = row.role == Role::Text;
            if !allowed
                || row.depth > 4
                || !clean(&row.text, if paragraph { 16384 } else { 512 }, paragraph)
                || (row.role == Role::Separator) != row.text.trim().is_empty()
                || (row.enabled && !matches!(row.role, Role::Item | Role::Button))
            {
                return Err(INVALID);
            }
        }
        Ok(())
    }
}

pub struct PanelInvocation {
    worker: Invocation,
    clicked: bool,
}
pub struct PanelResult {
    pending: Pending,
    clicked: bool,
}
impl Store {
    pub fn prepare_plugin_panel(
        &self,
        name: &str,
        token: &str,
        steps: &[Step],
    ) -> Result<PanelInvocation> {
        if steps.len() > MAX_STEPS {
            return Err(INVALID);
        }
        for (i, step) in steps.iter().enumerate() {
            let view = &step.screen;
            view.validate()?;
            if (i == 0) != (view.kind == Kind::Home)
                || (i > 0 && step.index < view.entries.len())
                || !view
                    .entries
                    .iter()
                    .chain(&view.rows)
                    .nth(step.index)
                    .is_some_and(|r| r.enabled)
            {
                return Err(INVALID);
            }
        }
        let trail = serde_json::to_string(steps).map_err(|_| INVALID)?;
        if trail.len() > 192 * 1024 {
            return Err(INVALID);
        }
        let mut worker = self.prepare_plugin_at(name, None, token)?;
        worker.request.panel = Some(trail);
        Ok(PanelInvocation {
            worker,
            clicked: !steps.is_empty(),
        })
    }
}
impl PanelInvocation {
    pub fn run(self) -> Result<PanelResult> {
        Ok(PanelResult {
            pending: self.worker.run()?,
            clicked: self.clicked,
        })
    }
}

#[derive(Serialize)]
pub struct Delta {
    pub key: String,
    pub before: Option<usize>,
    pub after: Option<usize>,
}
#[derive(Serialize)]
pub struct Preview {
    pub screen: Screen,
    pub messages: Vec<String>,
    pub changes: Vec<Delta>,
    pub receipt: Option<String>,
}

struct Approval {
    name: String,
    token: String,
    files: Files,
    receipt: String,
    issued: Instant,
}
#[derive(Default)]
pub struct Panels(Mutex<HashMap<String, Approval>>);
impl Panels {
    pub fn preview(&self, db: &Store, window: &str, output: PanelResult) -> Result<Preview> {
        let PanelResult {
            pending: Pending { origin, result },
            clicked,
        } = output;
        result.check(None)?;
        if origin.command.is_some()
            || origin.settings.is_some()
            || result.settings.is_some()
            || !result.commands.is_empty()
            || result.replacement.is_some()
        {
            return Err(FAILURE);
        }
        let screen = result.panel.ok_or(INVALID)?;
        screen.validate()?;
        if !clicked && screen.kind != Kind::Home {
            return Err(INVALID);
        }
        if db.storage(&origin.name)?.token != origin.token {
            return Err(STALE);
        }
        let mut slots = self.0.lock().map_err(|_| EXPIRED)?;
        slots.remove(window);
        slots.retain(|_, pending| pending.issued.elapsed() < AGE);
        let mut changes = vec![];
        let mut receipt = None;
        // Registration and opening the manager can never receive a write grant.
        if clicked && origin.original != result.files {
            if slots.len() >= 32 {
                return Err(Error::Invalid("等待确认的插件面板过多"));
            }
            for (key, old) in &origin.original {
                let new = result.files.get(key);
                if new != Some(old) {
                    changes.push(Delta {
                        key: key.clone(),
                        before: Some(old.len()),
                        after: new.map(String::len),
                    });
                }
            }
            for (key, new) in &result.files {
                if !origin.original.contains_key(key) {
                    changes.push(Delta {
                        key: key.clone(),
                        before: None,
                        after: Some(new.len()),
                    });
                }
            }
            let key = uuid::Uuid::new_v4().simple().to_string();
            receipt = Some(key.clone());
            slots.insert(
                window.to_owned(),
                Approval {
                    name: origin.name,
                    token: origin.token,
                    files: result.files,
                    receipt: key,
                    issued: Instant::now(),
                },
            );
        }
        Ok(Preview {
            screen,
            messages: result.messages,
            changes,
            receipt,
        })
    }
    pub fn apply(&self, db: &Store, window: &str, receipt: &str) -> Result<Storage> {
        let mut slots = self.0.lock().map_err(|_| EXPIRED)?;
        if slots.get(window).is_none_or(|a| a.receipt != receipt) {
            return Err(EXPIRED);
        }
        let action = slots.remove(window).ok_or(EXPIRED)?;
        drop(slots);
        if action.issued.elapsed() >= AGE {
            return Err(EXPIRED);
        }
        db.save_plugin_data(&action.name, &action.token, &action.files)
    }
    pub fn cancel(&self, window: &str, receipt: &str) {
        if let Ok(mut slots) = self.0.lock()
            && slots.get(window).is_some_and(|a| a.receipt == receipt)
        {
            slots.remove(window);
        }
    }
    pub fn close(&self, window: &str) {
        if let Ok(mut slots) = self.0.lock() {
            slots.remove(window);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn expired_grant_cannot_be_applied_or_replayed() {
        let db = Store::open(":memory:").unwrap();
        let panels = Panels::default();
        panels.0.lock().unwrap().insert(
            "main".into(),
            Approval {
                name: "temporary".into(),
                token: "v1".into(),
                files: Files::default(),
                receipt: "expired".into(),
                issued: Instant::now() - AGE,
            },
        );
        assert!(matches!(
            panels.apply(&db, "main", "expired"),
            Err(Error::Invalid(message)) if message.contains("已失效")
        ));
        assert!(panels.0.lock().unwrap().is_empty());
    }

    #[test]
    fn validate_rows_before_rendering() {
        let mut screen = Screen {
            entries: vec![],
            kind: Kind::Menu,
            title: "菜单".into(),
            rows: vec![Row {
                role: Role::Item,
                text: "<b>普通文字</b>".into(),
                enabled: true,
                depth: 4,
            }],
        };
        screen.validate().unwrap();
        screen.rows[0].depth = 5;
        assert!(screen.validate().is_err());
        screen.rows[0].depth = 0;
        screen.rows[0].role = Role::Text;
        assert!(screen.validate().is_err());
        screen.kind = Kind::Dock;
        assert!(screen.validate().is_err());
        screen.rows[0].enabled = false;
        screen.rows[0].text = "\u{202e}spoof".into();
        assert!(screen.validate().is_err());
        screen.rows[0].text = "a".repeat(16384);
        screen.validate().unwrap();
        screen.rows = vec![screen.rows[0].clone(); 4];
        assert!(screen.validate().is_err());
    }
}
