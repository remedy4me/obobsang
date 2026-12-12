use super::*;
use crate::api::{av, escape};
use regex::{Regex, RegexBuilder};

struct Terms {
    words: Vec<String>,
    pattern: Option<Regex>,
}
impl Terms {
    fn new(key: &str, template: bool) -> Result<Self> {
        if key.len() > 1024 || key.split_whitespace().count() > 32 {
            return Err(LIMIT);
        }
        let words: Vec<String> = if template {
            key.split_whitespace().map(str::to_owned).collect()
        } else {
            let mut words = vec![key.to_lowercase()];
            if !key.is_empty() {
                words.extend(key.split(' ').map(str::to_lowercase))
            }
            words
        };
        if words.len() > 33 {
            return Err(LIMIT);
        }
        let pattern = words
            .iter()
            .filter(|s| !s.is_empty())
            .map(|s| regex::escape(s))
            .collect::<Vec<_>>()
            .join("|");
        Ok(Self {
            words,
            pattern: if pattern.is_empty() {
                None
            } else {
                Some(
                    RegexBuilder::new(&pattern)
                        .case_insensitive(true)
                        .build()
                        .map_err(|_| LIMIT)?,
                )
            },
        })
    }
    fn mark(&self, s: &str) -> String {
        let Some(re) = &self.pattern else {
            return escape(s);
        };
        let mut out = String::new();
        let mut last = 0;
        for m in re.find_iter(s) {
            out.push_str(&escape(&s[last..m.start()]));
            out.push_str("<mark>");
            out.push_str(&escape(m.as_str()));
            out.push_str("</mark>");
            last = m.end();
        }
        out + &escape(&s[last..])
    }
    fn score(&self, s: &str, bonus: usize) -> usize {
        let s = s.to_lowercase();
        self.words
            .iter()
            .enumerate()
            .map(|(i, w)| {
                let count = s.matches(w).count();
                if i == 0 && count > 0 {
                    bonus + count
                } else {
                    count
                }
            })
            .sum()
    }
}
pub(super) fn templates(db: &Connection, ws: i64, v: &Value) -> Result<Value> {
    let key = required_string(v, "k")?;
    let terms = Terms::new(key, true)?;
    let mut q=db.prepare("SELECT path FROM current_resources WHERE workspace=? AND path GLOB 'templates/*' ORDER BY path")?;
    let mut out = Vec::new();
    let mut budget = 1usize << 20;
    for row in q.query_map([ws], |r| r.get::<_, String>(0))? {
        let path = row?;
        let rel = &path["templates/".len()..];
        if !relative(rel) || base(rel) == "README.md" || !rel.to_lowercase().ends_with(".md") {
            continue;
        }
        budget = budget.checked_sub(rel.len() + 128).ok_or(LIMIT)?;
        let name = base(rel).to_lowercase();
        let title = rel.strip_suffix(".md").unwrap_or(rel);
        let content = if title.contains('/') {
            format!("/{title}")
        } else {
            title.to_owned()
        };
        let lower = content.to_lowercase();
        if terms
            .words
            .iter()
            .any(|word| !lower.contains(&word.to_lowercase()))
        {
            continue;
        }
        let score: f64 = terms
            .words
            .iter()
            .map(|word| av::similarity(&name, word))
            .sum();
        out.push((
            score,
            json!({"path":path,"relativePath":rel,"content":terms.mark(&content)}),
        ))
    }
    out.sort_by(|a, b| b.0.total_cmp(&a.0));
    Ok(json!({"templates":out.into_iter().map(|(_,item)|item).collect::<Vec<_>>(),"k":key}))
}

fn matcher(v: &Value) -> Result<impl Fn(&str, &str) -> bool> {
    let field = v["field"].as_str().unwrap_or_default();
    let mode = v["mode"].as_str().unwrap_or_default();
    let value = v["value"].as_str().unwrap_or_default();
    if !v.is_null() {
        let wrap = |e| match e {
            Error::Api { code, msg, data } => Error::Api {
                code,
                msg: format!("Field [match] has an invalid type: {msg}"),
                data,
            },
            other => other,
        };
        if !v["field"].is_null() {
            required_string(v, "field").map_err(wrap)?;
            if !matches!(field, "name" | "path") {
                return Err(Error::Invalid(
                    "Field [match] has an invalid type: Field [field] has an invalid value",
                ));
            }
        }
        required_string(v, "mode").map_err(wrap)?;
        if !matches!(mode, "prefix" | "suffix" | "regex") {
            return Err(Error::Invalid(
                "Field [match] has an invalid type: Field [mode] has an invalid value",
            ));
        }
        required_string(v, "value").map_err(wrap)?;
    }
    if value.len() > 1024 {
        return Err(Error::Invalid("asset match is too long"));
    }
    let re = if mode == "regex" {
        Some(
            RegexBuilder::new(value)
                .size_limit(1 << 20)
                .dfa_size_limit(1 << 20)
                .build()
                .map_err(|_| Error::Invalid("invalid asset regex"))?,
        )
    } else {
        None
    };
    let lower = value.to_lowercase();
    Ok(move |name: &str, path: &str| {
        let s = if field == "path" { path } else { name };
        value.is_empty()
            || match mode {
                "prefix" => s.to_lowercase().starts_with(&lower),
                "suffix" => s.to_lowercase().ends_with(&lower),
                _ => re.as_ref().is_some_and(|r| r.is_match(s)),
            }
    })
}
fn clean(name: &str) -> String {
    let (stem, ext) = name.rfind('.').map_or((name, ""), |at| name.split_at(at));
    if let Some((prefix, id)) = stem.split_at_checked(stem.len().saturating_sub(22))
        && let Some(label) = prefix.strip_suffix('-')
        && valid(id)
    {
        return format!("{label}{ext}");
    }
    name.to_owned()
}
pub(super) fn assets(db: &Connection, ws: i64, v: &Value) -> Result<Value> {
    let key = required_string(v, "k")?;
    let terms = Terms::new(key, false)?;
    let page = |k: &str, default: usize| -> Result<usize> {
        let field = &v[k];
        if field.is_null() {
            return Ok(default);
        }
        let n = field.as_i64().ok_or_else(|| bad_type(k, field, "int"))?;
        if n <= 0 || k == "pageSize" && n > 64 {
            return Err(Error::Invalid("invalid asset search page"));
        }
        Ok(n as usize)
    };
    let page_size = page("pageSize", 64)?;
    let start = (page("page", 1)? - 1).saturating_mul(page_size);
    let filter = matcher(&v["match"])?;
    let exts = string_array(v, "exts", false)?
        .into_iter()
        .map(|s| s.trim().trim_start_matches('.').to_lowercase())
        .collect::<BTreeSet<_>>();
    let metadata = optional_bool(v, "includeMetadata")? && !key.trim().is_empty();
    let mut hits = BTreeMap::<String, usize>::new();
    if metadata {
        let mut budget = 8usize << 20;
        links::visit_documents(db, ws, |doc, _, _| {
            links::walk(&doc.root, "", &mut |node, _| {
                if let Some((src, _)) = links::image(node) {
                    let score: usize = crate::api::order::children(node)
                        .iter()
                        .filter(|n| n["Type"] == "NodeLinkText" || n["Type"] == "NodeLinkTitle")
                        .map(|n| terms.score(n["Data"].as_str().unwrap_or_default(), 32))
                        .sum();
                    if score > 0
                        && let Some(path) = links::normalized(src)
                    {
                        budget = budget.checked_sub(path.len() + 64).ok_or(LIMIT)?;
                        *hits.entry(path).or_default() += score
                    }
                }
                Ok(())
            })
        })?;
    }
    if !db.table_exists(None, "asset_times")? {
        return Err(TIMES);
    }
    let mut q = db.prepare(
        "SELECT path,CASE WHEN edited IS NULL THEN modified_ms END
         FROM current_resources LEFT JOIN asset_times ON asset=id
         WHERE workspace=? AND path GLOB 'assets/*'",
    )?;
    let mut rows = q.query([ws])?;
    let mut items = Vec::new();
    let mut budget = 16usize << 20;
    while let Some(r) = rows.next()? {
        let path: &str = r.get_ref(0)?.as_str().map_err(|_| PATH)?;
        if !local(path) || path.ends_with(".sya") {
            continue;
        }
        let name = clean(base(path));
        if !exts.is_empty()
            && !name
                .rsplit_once('.')
                .is_some_and(|(_, ext)| !ext.is_empty() && exts.contains(&ext.to_lowercase()))
            || !filter(&name, path)
        {
            continue;
        }
        let mut score = terms.score(&name, 64) + terms.score(path, 64);
        if metadata {
            score += hits.get(path).copied().unwrap_or(0);
            if let Some(text) = ocr(db, ws, path)? {
                score += terms.score(&text, 32)
            }
        }
        if score == 0 {
            continue;
        }
        budget = budget
            .checked_sub(path.len() + name.len() + 96)
            .ok_or(LIMIT)?;
        let modified = r.get::<_, Option<i64>>(1)?.ok_or(TIMES)?;
        items.push((
            std::cmp::Reverse(score),
            path.to_owned(),
            name,
            modified.div_euclid(1000),
        ))
    }
    items.sort_unstable();
    let items = items.into_iter().skip(start).take(page_size);
    Ok(Value::Array(items.map(|(_,path,name,updated)| {
        json!({"hName":terms.mark(&name),"path":path,"updated":updated})
    }).collect()))
}
