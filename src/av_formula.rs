//! Compile native key.template and key.renderTemplate against the current
//! row schema. Derived values never enter the AV, even transiently.
#[path = "av_formula_values.rs"]
mod values;
use super::{Store, array, blocks, fields, links::Links, text, writable_view_index};
use crate::{
    Error, Result,
    templates::formula::{Budget, Program},
};
use rusqlite::{Connection, Transaction, TransactionBehavior};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::HashMap;
use values::Input;

const INVALID: Error = Error::Invalid("数据库模板或输入值无效");
const LIMIT_MESSAGE: &str = "数据库模板超过安全计算或输出限制";
const LIMIT: Error = Error::Invalid(LIMIT_MESSAGE);
const UNRESOLVED: &str = "模板存在循环依赖、依赖字段错误或超过七轮解析上限";
type Cells<'a> = HashMap<(&'a str, &'a str), &'a Value>;

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FormulaEdit {
    pub field: Option<String>,
    pub name: String,
    pub source: String,
}
#[derive(Debug, Serialize)]
pub struct FormulaStatus {
    pub locked: bool,
    pub id: String,
    pub source: String,
    pub error: Option<&'static str>,
}
#[derive(Debug, Serialize)]
pub struct FormulaPreview {
    pub id: String,
    pub samples: Vec<(String, String)>,
    pub total: usize,
}

#[derive(Default)]
pub(crate) struct Projection<'a> {
    pub status: Vec<FormulaStatus>,
    values: HashMap<&'a str, HashMap<&'a str, String>>,
}
impl Projection<'_> {
    pub fn get(&self, field: &str, row: &str) -> Option<&str> {
        self.values.get(field)?.get(row).map(String::as_str)
    }
}
fn slot(key: &Value) -> &'static str {
    if key["type"] == "template" {
        "template"
    } else {
        "renderTemplate"
    }
}
fn active(k: &Value) -> bool {
    k["type"] == "template"
        || k.get("renderTemplate")
            .is_some_and(|s| !s.is_null() && s.as_str().is_none_or(|v| !v.trim().is_empty()))
}
pub(super) fn has_formulas(doc: &Value) -> bool {
    array(&doc["keyValues"]).iter().any(|f| active(&f["key"]))
}
fn message(error: Error) -> &'static str {
    if let Error::Invalid(s) = error {
        s
    } else {
        "数据库模板无法计算"
    }
}
struct Job<'a> {
    id: &'a str,
    index: usize,
    display: bool,
    program: Program<'a>,
    inputs: Vec<Input<'a>>,
}
impl<'a> Job<'a> {
    fn prepare(fields: &'a [Value], key: &'a Value, index: usize) -> Result<Self> {
        let content = key
            .get(slot(key))
            .map_or(Ok(""), |s| s.as_str().ok_or(INVALID))?;
        let program = Program::compile(content)?;
        let inputs = program
            .refs
            .iter()
            .map(|r| Input::resolve(fields, r))
            .collect::<Result<_>>()?;
        Ok(Self {
            id: text(&key["id"]),
            index,
            display: key["type"] != "template",
            program,
            inputs,
        })
    }
    fn compute(
        &self,
        ctx: &Context<'a, '_>,
        outputs: &Projection,
        budget: &mut Budget,
        error: &mut Option<&'static str>,
    ) -> Result<HashMap<&'a str, String>> {
        let mut rendered = HashMap::new();
        if ctx.rows.is_empty() && self.inputs.is_empty() {
            self.program.render(ctx.db, &[], budget)?;
        }
        for pk in ctx.rows {
            let row = text(&pk["blockID"]);
            budget.steps = budget
                .steps
                .checked_sub(1 + self.inputs.len())
                .ok_or(LIMIT)?;
            let result = (|| {
                let mut cells = Vec::with_capacity(self.inputs.len());
                for binding in &self.inputs {
                    if binding.key["type"] == "template" && outputs.get(binding.id, row).is_none() {
                        return Err(Error::Invalid("当前行依赖的公式无法计算"));
                    }
                    let value = binding.read(ctx.db, row, ctx.cells, outputs, ctx.links)?;
                    budget.bytes = budget.bytes.checked_sub(value.size()).ok_or(LIMIT)?;
                    cells.push(value);
                }
                self.program.render(ctx.db, &cells, budget)
            })();
            match result {
                Ok(text) => {
                    rendered.insert(row, text);
                }
                Err(e) => {
                    let exhausted = matches!(e, Error::Invalid(LIMIT_MESSAGE));
                    *error = Some(message(e));
                    if exhausted || budget.bytes == 0 || budget.steps == 0 {
                        break;
                    }
                }
            }
        }
        Ok(rendered)
    }
}
struct Context<'a, 'b> {
    rows: &'a [Value],
    db: &'b Connection,
    cells: &'b Cells<'a>,
    links: &'b Links,
}
pub(super) fn evaluate<'a>(
    db: &Connection,
    doc: &'a Value,
    cells: &Cells<'a>,
    links: &Links,
) -> Projection<'a> {
    let mut out = Projection::default();
    if !has_formulas(doc) {
        return out;
    }
    let fields = array(&doc["keyValues"]);
    let mut primary = fields.iter().filter(|f| f["key"]["type"] == "block");
    let first = primary.next();
    let rows = first.map_or(&[][..], |f| array(&f["values"]));
    let ctx = Context {
        rows,
        db,
        cells,
        links,
    };
    let valid = first.is_some() && primary.next().is_none();
    let mut jobs = Vec::new();
    let mut bytes = 0usize;
    for key in fields.iter().map(|f| &f["key"]).filter(|k| active(k)) {
        let index = out.status.len();
        let source = text(&key[slot(key)]);
        bytes = bytes.saturating_add(source.len());
        let allowed = bytes <= 256 * 1024
            && source.len() <= 32768
            && fields.len() <= 1024
            && index < 128
            && rows.len().saturating_mul(index + 1) <= 100_000;
        let mut status = FormulaStatus {
            locked: !allowed || key.get(slot(key)).is_some_and(|v| !v.is_string()),
            id: text(&key["id"]).into(),
            source: if allowed {
                source.into()
            } else {
                String::new()
            },
            error: None,
        };
        let job = if !valid {
            Err(INVALID)
        } else if !allowed {
            Err(LIMIT)
        } else {
            Job::prepare(fields, key, index)
        };
        match job {
            Ok(job) => jobs.push(job),
            Err(e) => status.error = Some(message(e)),
        }
        out.status.push(status);
    }
    let mut budget = Budget {
        now: chrono::Utc::now().timestamp(),
        steps: 2_000_000,
        bytes: 32 * 1024 * 1024,
    };
    // The kernel resolves template fields in at most seven passes and only
    // then evaluates ordinary display templates against stored values.
    for pass in 0..8 {
        jobs.retain(|job| {
            if (pass == 7) != job.display
                || job
                    .inputs
                    .iter()
                    .any(|v| v.key["type"] == "template" && !out.values.contains_key(v.id))
            {
                return true;
            }
            let mut error = None;
            match job.compute(&ctx, &out, &mut budget, &mut error) {
                Ok(values) => {
                    out.values.insert(job.id, values);
                    out.status[job.index].error = error;
                }
                Err(e) => out.status[job.index].error = Some(message(e)),
            }
            false
        });
    }
    for job in jobs {
        out.status[job.index].error = Some(UNRESOLVED);
    }
    out
}

impl Store {
    fn project_formulas<'a>(
        &self,
        workspace: i64,
        id: i64,
        doc: &'a Value,
    ) -> Result<Projection<'a>> {
        let definitions = array(&doc["keyValues"]);
        let links = self.view_links(
            workspace,
            id,
            doc,
            &definitions
                .iter()
                .filter(|f| f["key"]["type"] == "relation")
                .collect::<Vec<_>>(),
        )?;
        let mut cells = HashMap::new();
        for f in definitions {
            for cell in array(&f["values"]) {
                cells.insert((text(&f["key"]["id"]), text(&cell["blockID"])), cell);
            }
        }
        Ok(evaluate(&self.0, doc, &cells, &links))
    }

    pub fn preview_table_formula(
        &self,
        id: i64,
        revision: i64,
        view: &str,
        edit: FormulaEdit,
    ) -> Result<FormulaPreview> {
        self.change_formula(id, revision, view, edit, false)
    }
    pub fn set_table_formula(
        &self,
        id: i64,
        revision: i64,
        view: &str,
        edit: FormulaEdit,
    ) -> Result<FormulaPreview> {
        self.change_formula(id, revision, view, edit, true)
    }
    fn change_formula(
        &self,
        id: i64,
        revision: i64,
        view: &str,
        edit: FormulaEdit,
        save: bool,
    ) -> Result<FormulaPreview> {
        let tx = Transaction::new_unchecked(
            &self.0,
            if save {
                TransactionBehavior::Immediate
            } else {
                TransactionBehavior::Deferred
            },
        )?;
        let (workspace, mut doc) = self.field_source(id, revision)?;
        let index = writable_view_index(&doc, view)?;
        let settings = fields::settings(&doc, &doc["views"][index])?;
        if edit.source.len() > 32768 || edit.source.contains('\0') {
            return Err(LIMIT);
        }
        let field = if let Some(field) = edit.field {
            let key = &mut doc["keyValues"]
                .as_array_mut()
                .ok_or(INVALID)?
                .iter_mut()
                .find(|f| f["key"]["id"] == field)
                .ok_or(INVALID)?["key"];
            let name = slot(key);
            if !fields::canonical(key, &["template", "renderTemplate"])
                || key
                    .get(name)
                    .is_some_and(|v| !v.is_string() || text(v).len() > 32768)
                || (!edit.source.trim().is_empty()
                    && !matches!(
                        text(&key["type"]),
                        "template"
                            | "block"
                            | "text"
                            | "number"
                            | "select"
                            | "mSelect"
                            | "date"
                            | "checkbox"
                            | "email"
                            | "url"
                            | "phone"
                            | "relation"
                    ))
            {
                return Err(INVALID);
            }
            if name == "renderTemplate" && edit.source.trim().is_empty() {
                key.as_object_mut().ok_or(INVALID)?.remove(name);
            } else {
                key[name] = json!(edit.source);
            }
            field
        } else {
            if edit.source.trim().is_empty() {
                return Err(INVALID);
            }
            let new = blocks::new_id(&tx, &blocks::stamp(&tx)?)?;
            let mut key = fields::key(&new, &edit.name, "template")?;
            key["template"] = json!(edit.source);
            fields::append(&mut doc, key, settings.last().map(|s| s.id.as_str()))?;
            fields::reveal_calendar_column(&mut doc["views"][index], &new)?;
            new
        };
        let definitions = array(&doc["keyValues"]);
        let projection = self.project_formulas(workspace, id, &doc)?;
        if let Some(error) = projection
            .status
            .iter()
            .find(|s| s.id == field)
            .and_then(|s| s.error)
        {
            return Err(Error::Invalid(error));
        }
        // A valid change can still break a dependent expression or exhaust
        // the remaining budget. Existing unrelated errors do not lock the AV.
        if projection.status.iter().any(|s| s.error.is_some()) {
            let original = self.field_source(id, revision)?.1;
            let prior = self.project_formulas(workspace, id, &original)?;
            if projection.status.iter().any(|s| {
                s.error.is_some()
                    && !prior
                        .status
                        .iter()
                        .any(|old| old.id == s.id && old.error.is_some())
            }) {
                return Err(Error::Invalid(
                    "修改会导致其他公式无法计算，请先检查依赖字段",
                ));
            }
        }
        let primary = definitions
            .iter()
            .find(|f| f["key"]["type"] == "block")
            .ok_or(INVALID)?;
        let rows = array(&primary["values"]);
        let samples = rows
            .iter()
            .take(5)
            .map(|cell| {
                let text_value = projection
                    .get(&field, text(&cell["blockID"]))
                    .unwrap_or_default();
                (
                    text(&cell["block"]["content"]).chars().take(128).collect(),
                    text_value.to_owned(),
                )
            })
            .collect();
        let result = FormulaPreview {
            id: field,
            samples,
            total: rows.len(),
        };
        if save {
            self.write_table(id, revision, &doc)?;
        }
        tx.commit()?;
        Ok(result)
    }
}

// Never guess whether a formula using an unsupported expression depends
// on a removed key. A reference by name is as significant as an explicit ID.
pub(super) fn removal_dependencies(doc: &Value, field: &str) -> Vec<String> {
    let fields = array(&doc["keyValues"]);
    let mut issues = Vec::new();
    for (index, f) in fields.iter().enumerate() {
        let key = &f["key"];
        if !active(key) || key["id"] == field || key[slot(key)] == "" {
            continue;
        }
        let name = text(&key["name"]);
        match Job::prepare(fields, key, index) {
            Ok(job) if job.inputs.iter().any(|v| v.id == field) => {
                issues.push(format!("公式「{name}」引用此字段"))
            }
            Err(_) => issues.push(format!("无法排除公式「{name}」的依赖")),
            _ => (),
        }
    }
    issues
}

// A name-based template must not silently follow a different column after a
// rename or name swap. ID-based references remain valid.
pub(super) fn check_renames(doc: &Value, requested: &[super::Placement]) -> Result<()> {
    let fields = array(&doc["keyValues"]);
    if !has_formulas(doc) {
        return Ok(());
    }
    let changed: std::collections::HashSet<_> = requested
        .iter()
        .filter(|p| {
            fields
                .iter()
                .any(|f| f["key"]["id"] == p.id && text(&f["key"]["name"]) != p.name.trim())
        })
        .map(|p| &*p.id)
        .collect();
    if changed.is_empty() {
        return Ok(());
    }
    for key in fields.iter().map(|v| &v["key"]).filter(|k| active(k)) {
        let Ok(formula) = Program::compile(text(&key[slot(key)])) else {
            continue;
        };
        for r in formula.refs.iter().filter(|r| !r.id) {
            if let Ok(input) = Input::resolve(fields, r)
                && input.uses_name()
                && changed.contains(input.id)
            {
                return Err(Error::Invalid(
                    "此字段被模板按名称引用，请先改用字段 ID 引用再重命名",
                ));
            }
        }
    }
    Ok(())
}

// Calendar projection only. Do not persist a parsed date or make the stored
// date editable through drag-and-drop while its display template is active.
pub(super) fn calendar_date(key: &Value, value: &str) -> Option<super::DateCell> {
    use chrono::{Datelike, Local, NaiveDate, NaiveTime};
    let value = value.trim();
    let (date, time) = match value.rsplit_once(['T', ' ']) {
        Some((date, time)) if time.contains(':') => {
            let fmt = if time.len() == 5 { "%H:%M" } else { "%H:%M:%S" };
            (
                date.trim(),
                Some(NaiveTime::parse_from_str(time, fmt).ok()?),
            )
        }
        _ => (value, None),
    };
    let format = match text(&key["dateFormat"]) {
        "year-month-day" => "%Y/%m/%d",
        "month-day-year" => "%m/%d/%Y",
        "day-month-year" => "%d/%m/%Y",
        _ => "%Y年%m月%d日",
    };
    let date = ["%Y-%m-%d", format, "%Y年%m月%d日"]
        .into_iter()
        .find_map(|fmt| NaiveDate::parse_from_str(date, fmt).ok())?;
    if !(1..=9999).contains(&date.year()) {
        return None;
    }
    let local = date
        .and_time(time.unwrap_or_default())
        .and_local_timezone(Local)
        .earliest()?;
    Some(super::DateCell {
        start: Some(local.timestamp_millis()),
        end: None,
        date_only: time.is_none(),
    })
}
