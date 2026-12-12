//! A settings operation can only replace the same installation's private JSON.
//! Form structure and storage revision are compared again at commit time.
use super::{FAILURE, Invocation, STALE};
use crate::{Error, Result, Store};
use serde::{Deserialize, Serialize};
use std::collections::HashSet;

const BAD: Error = Error::Invalid("插件设置格式不支持、内容超限或输入值无效");
const MAX: usize = 64 * 1024;

#[derive(Serialize, Deserialize, Debug, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Choice {
    pub label: String,
    pub value: String,
}
#[derive(Serialize, Deserialize, Debug, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum Kind {
    Text,
    Textarea,
    Checkbox,
    Select,
}
#[derive(Serialize, Deserialize, Debug, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Field {
    pub title: String,
    pub description: String,
    pub kind: Kind,
    pub value: String,
    pub choices: Vec<Choice>,
}
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Submission {
    pub fields: Vec<Field>,
    pub values: Vec<String>,
}
pub(super) enum Mode {
    Preview,
    Save(Submission),
}

fn text(s: &str, max: usize) -> bool {
    s.len() <= max && !s.contains(char::is_control)
}
impl Field {
    fn valid_value(&self, value: &str) -> bool {
        match self.kind {
            Kind::Checkbox => matches!(value, "true" | "false"),
            Kind::Select => self.choices.iter().any(|item| item.value == value),
            Kind::Text => text(value, 4096),
            Kind::Textarea => value.len() <= 16384 && !value.contains(['\0', '\r']),
        }
    }
    fn valid(&self) -> bool {
        if self.title.trim().is_empty()
            || !text(&self.title, 512)
            || self.description.len() > 2048
            || self.description.contains('\0')
            || self.choices.len() > 128
            || (self.kind == Kind::Select) == self.choices.is_empty()
        {
            return false;
        }
        let mut seen = HashSet::new();
        self.choices
            .iter()
            .all(|c| text(&c.label, 512) && text(&c.value, 512) && seen.insert(&c.value))
            && self.valid_value(&self.value)
    }
}

fn validate(fields: &[Field]) -> Result<()> {
    if fields.len() > 32
        || !fields.iter().all(Field::valid)
        || serde_json::to_vec(fields).map_err(|_| BAD)?.len() > MAX
    {
        return Err(BAD);
    }
    Ok(())
}

impl Store {
    pub fn prepare_plugin_settings(
        &self,
        name: &str,
        token: &str,
        submission: Option<Submission>,
    ) -> Result<Invocation> {
        let mut work = self.prepare_plugin_at(name, None, token)?;
        if let Some(form) = &submission {
            validate(&form.fields)?;
            if form.fields.is_empty()
                || form.fields.len() != form.values.len()
                || form
                    .fields
                    .iter()
                    .zip(&form.values)
                    .any(|(field, v)| !field.valid_value(v))
                || serde_json::to_vec(&form.values).map_err(|_| BAD)?.len() > MAX
            {
                return Err(BAD);
            }
        }
        work.request.settings = Some(serde_json::to_string(&submission).map_err(|_| BAD)?);
        work.origin.settings = Some(submission.map_or(Mode::Preview, Mode::Save));
        Ok(work)
    }
}

pub(super) fn can_commit(mode: Option<&Mode>, fields: Option<&[Field]>) -> Result<bool> {
    match (mode, fields) {
        (None, None) => Ok(false),
        (Some(Mode::Preview), Some(fields)) => {
            validate(fields)?;
            Ok(false)
        }
        (Some(Mode::Save(form)), Some(fields)) => {
            validate(fields)?;
            if fields != form.fields {
                return Err(STALE);
            }
            Ok(true)
        }
        _ => Err(FAILURE),
    }
}
