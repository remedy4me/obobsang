// Resolve only stock block and basic QA templates. Never present a partial
// answer when a required block is absent, in another notebook or ambiguous.
use super::{FIELD, Journal, Revision, SCHEMA, TEMPLATE, invalid, stable_id, text, unique_block};
use crate::Result;
use rusqlite::{Statement, params};
use serde_json::json;
use std::collections::{BTreeMap, BTreeSet};

pub(super) struct Face {
    pub note: i64,
    pub title: String,
    pub versions: Vec<(i64, i64)>,
    pub block: String,
    pub direction: String,
    pub prompt: Option<String>,
    pub content: String,
}

pub(super) struct References<'a> {
    sources: BTreeMap<&'a str, Vec<&'a Revision>>,
    conflicts: BTreeSet<&'a str>,
}
impl<'a> References<'a> {
    pub fn new(journal: &'a Journal) -> Self {
        let mut sources: BTreeMap<_, Vec<_>> = BTreeMap::new();
        let mut conflicts = BTreeSet::new();
        for ((kind, _), heads) in &journal.entries {
            if kind != "cardSourceRef" {
                continue;
            }
            for head in heads.values().filter(|h| !h.deleted) {
                let Some(id) = head.payload["sourceID"].as_str() else {
                    continue;
                };
                if heads.len() != 1 {
                    conflicts.insert(id);
                }
                sources.entry(id).or_default().push(head);
            }
        }
        for refs in sources.values_mut() {
            refs.sort_by_key(|r| r.payload["sort"].as_u64());
        }
        Self { sources, conflicts }
    }

    fn blocks(&self, j: &Journal, id: &str) -> Option<Vec<&'a str>> {
        let card = j.get("card", id)?;
        let sid = card["sourceID"].as_str()?;
        let source = j.get("cardSource", sid)?;
        let refs = self.sources.get(sid)?;
        let direction = card["variantKey"].as_str()?;
        let tid = card["templateID"].as_str()?;
        if card["id"] != id
            || card["generationStatus"] != "active"
            || source["id"] != sid
            || source["status"] != "active"
            || self.conflicts.contains(sid)
            || source["primaryRefID"] != refs.first()?.id
        {
            return None;
        }
        let quick = direction == "legacy-quick";
        let prompt = if quick {
            String::new()
        } else {
            stable_id(&["builtin", "basic-qa-prompt-field"])
        };
        let answer = if quick {
            String::new()
        } else {
            stable_id(&["builtin", "basic-qa-answer-field"])
        };
        if quick {
            if tid != TEMPLATE
                || source["schemaID"] != SCHEMA
                || source["sourceType"] != "block"
                || refs.len() != 1
            {
                return None;
            }
        } else {
            let schema = stable_id(&["builtin", "basic-qa-schema"]);
            let template = j.get("cardTemplate", tid)?;
            let (first, last) = match direction {
                "forward" => (&prompt, &answer),
                "reverse" => (&answer, &prompt),
                _ => return None,
            };
            if refs.len() < 2
                || source["schemaID"] != schema
                || source["sourceType"] != "qa"
                || source["generationConfig"] != json!({"type":"basic"})
                || j.get("cardSchema", &schema)?["builtinType"] != "basic-qa"
                || tid != stable_id(&["builtin", &format!("basic-qa-{direction}-template")])
                || id != stable_id(&["generated-card", sid, tid, direction])
                || template["enabled"] != true
                || template["schemaID"] != schema
                || template["frontSpec"] != json!({"type":"field","fieldID":first})
                || template["backSpec"] != json!({"type":"fields","fieldIDs":[first,last]})
                || !source["disabledTemplateIDs"].is_null()
                    && source["disabledTemplateIDs"]
                        .as_array()?
                        .iter()
                        .any(|v| v == tid)
            {
                return None;
            }
        }
        let mut seen = BTreeSet::new();
        let mut blocks = Vec::new();
        for (index, r) in refs.iter().enumerate() {
            let p = &r.payload;
            let block = p["entityID"].as_str()?;
            let (role, field) = if quick {
                ("content", FIELD)
            } else if index == 0 {
                ("front", prompt.as_str())
            } else {
                ("back", answer.as_str())
            };
            if p["id"] != r.id
                || p["entityType"] != "block"
                || p["required"] != true
                || p["role"] != role
                || p["fieldID"] != field
                || p["sort"] != index
                || block.is_empty()
                || !seen.insert(block)
            {
                return None;
            }
            blocks.push(block);
        }
        Some(blocks)
    }

    pub fn resolve(
        &self,
        j: &Journal,
        id: &str,
        query: &mut Statement<'_>,
        book: i64,
    ) -> Result<Option<Face>> {
        let Some(blocks) = self.blocks(j, id) else {
            return Ok(None);
        };
        let direction = j.get("card", id).ok_or_else(invalid)?["variantKey"]
            .as_str()
            .ok_or_else(invalid)?;
        let qa = direction != "legacy-quick";
        let mut face = Face {
            note: 0,
            title: String::new(),
            versions: Vec::new(),
            block: blocks[0].into(),
            direction: direction.into(),
            prompt: None,
            content: String::new(),
        };
        let mut cached = None;
        for (index, block) in blocks.into_iter().enumerate() {
            let mut rows = query.query(params![book, block])?;
            let Some(row) = rows.next()? else {
                return Ok(None);
            };
            let Some(note) = row.get::<_, Option<i64>>(1)? else {
                return Ok(None);
            };
            if index == 0 {
                face.note = note;
                face.title = row.get(2)?;
            }
            if face.versions.last().is_none_or(|&(prev, _)| prev != note) {
                let raw = row.get_ref(3)?.as_str().map_err(|_| invalid())?;
                cached = Some(
                    serde_json::from_str(raw.trim_start_matches('\u{feff}'))
                        .map_err(|_| invalid())?,
                );
                face.versions.push((note, row.get(4)?));
            }
            let Some(node) = unique_block(cached.as_ref().ok_or_else(invalid)?, block) else {
                return Ok(None);
            };
            if qa
                && (!matches!(node["Type"].as_str(), Some("NodeParagraph" | "NodeHeading"))
                    || !node["Children"].as_array().is_some_and(|items| {
                        items.iter().all(|c| {
                            matches!(
                                c["Type"].as_str(),
                                Some(
                                    "NodeText"
                                        | "NodeTextMark"
                                        | "NodeKramdownSpanIAL"
                                        | "NodeHardBreak"
                                        | "NodeSoftBreak"
                                )
                            )
                        })
                    }))
            {
                return Ok(None);
            }
            let mut value = String::new();
            text(node, &mut value);
            let value = value.trim_end();
            if value.is_empty() {
                return Ok(None);
            }
            if qa && index == 0 {
                face.prompt = Some(value.into());
            } else {
                if !face.content.is_empty() {
                    face.content.push('\n');
                }
                face.content.push_str(value);
            }
        }
        if direction == "reverse" {
            std::mem::swap(face.prompt.as_mut().ok_or_else(invalid)?, &mut face.content);
        }
        Ok(Some(face))
    }
}
