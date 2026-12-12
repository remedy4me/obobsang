//! Authorization is scoped to one chosen plugin and one immutable selection.
//! A menu grant is single-use and distinct from the eventual write grant.
use super::{
    ApprovalKind, EXPIRED, EditorInvocation, Grant, Purpose, Selection, Sessions, UNSUPPORTED,
    check,
};
use crate::{
    Error, Result, Store, format,
    plugin_runtime::{FAILURE, panel::Screen},
};
use serde::{Deserialize, Serialize};

#[derive(Deserialize, Serialize)]
#[serde(tag = "kind", rename_all = "kebab-case", deny_unknown_fields)]
pub enum MenuScope {
    OpenMenuContent,
    ClickBlockicon { id: String, block_type: String },
}

#[derive(Serialize)]
struct Dispatch<'a> {
    scope: &'a MenuScope,
    expected: Option<&'a Screen>,
    index: Option<usize>,
}

impl MenuScope {
    fn validate(&self, db: &Store, s: &Selection) -> Result<()> {
        check(&s.text)?;
        s.process(db, None)?;
        let Self::ClickBlockicon { id, block_type } = self else {
            return Ok(());
        };
        // Never pass an arbitrary block identifier or infer permission
        // for siblings. An exact, single-leaf block must be selected.
        let Some([block, 0]) = s.path.as_deref() else {
            return Err(UNSUPPORTED);
        };
        if !crate::api::valid(id) || s.start != 0 || s.text.is_empty() {
            return Err(UNSUPPORTED);
        }
        let root = db.read_document(s.id, s.revision, false)?;
        let parent = &root["Children"][*block];
        if parent["ID"].as_str() != Some(id) || parent["Type"].as_str() != Some(block_type) {
            return Err(Error::Conflict);
        }
        let children = parent["Children"].as_array().ok_or(UNSUPPORTED)?;
        if children.len() != 1 {
            return Err(UNSUPPORTED);
        }
        let (raw, span, _) = format::editor_text_span(children, 0, 0, s.end)?;
        if span.end != raw.len() {
            return Err(UNSUPPORTED);
        }
        Ok(())
    }
}

impl Store {
    pub fn prepare_editor_menu(
        &self,
        name: &str,
        token: &str,
        selection: Selection,
        scope: MenuScope,
    ) -> Result<EditorInvocation> {
        let grant = Grant {
            selection,
            name: name.into(),
            token: token.into(),
        };
        prepare(self, grant, scope, None)
    }
}

fn prepare(
    db: &Store,
    grant: Grant,
    scope: MenuScope,
    item: Option<(Screen, usize)>,
) -> Result<EditorInvocation> {
    scope.validate(db, &grant.selection)?;
    let mut worker = db.prepare_plugin_at(&grant.name, None, &grant.token)?;
    worker.request.selection = Some(grant.selection.text.clone());
    worker.request.menu = Some(
        serde_json::to_string(&Dispatch {
            scope: &scope,
            expected: item.as_ref().map(|(screen, _)| screen),
            index: item.as_ref().map(|(_, i)| *i),
        })
        .map_err(|_| FAILURE)?,
    );
    Ok(EditorInvocation {
        worker,
        grant,
        purpose: match item {
            Some((screen, _)) => Purpose::Click(screen),
            None => Purpose::Menu(scope),
        },
    })
}

impl Sessions {
    pub fn prepare_menu_click(
        &self,
        db: &Store,
        window: &str,
        receipt: &str,
        index: usize,
    ) -> Result<EditorInvocation> {
        let approval = self.take(window, receipt)?;
        let ApprovalKind::Menu(scope, screen) = approval.action else {
            return Err(EXPIRED);
        };
        if !screen.rows.get(index).is_some_and(|row| row.enabled) {
            return Err(EXPIRED);
        }
        prepare(db, approval.grant, scope, Some((screen, index)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::plugin_runtime::{
        editor::{Approval, LIFETIME},
        panel::Kind,
    };
    use std::time::Instant;

    #[test]
    fn expired_or_closed_windows_cannot_replay_their_menu() {
        let sessions = Sessions::default();
        for close in [false, true] {
            let now = Instant::now();
            let approval = Approval {
                created: if close { now } else { now - LIFETIME },
                key: "ticket".into(),
                grant: Grant {
                    name: "test".into(),
                    token: "v1".into(),
                    selection: Selection {
                        id: 1,
                        revision: 1,
                        path: None,
                        start: 0,
                        end: 0,
                        text: String::new(),
                    },
                },
                action: ApprovalKind::Menu(
                    MenuScope::OpenMenuContent,
                    Screen {
                        entries: vec![],
                        kind: Kind::Menu,
                        title: "Menu".into(),
                        rows: vec![],
                    },
                ),
            };
            sessions.0.lock().unwrap().insert("main".into(), approval);
            if close {
                sessions.close("main");
            }
            assert!(sessions.take("main", "ticket").is_err());
            assert!(sessions.0.lock().unwrap().is_empty());
        }
    }
}
