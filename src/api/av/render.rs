//! Read-only projection for the original Protyle AV renderer. Never persist
//! synthesized cells, auto-create files, or execute remote template requests.
use super::*;
use std::cmp::Ordering;
use std::collections::{BTreeSet, HashSet};

// Old layout-local fields are dropped by the public AV schema. Move them
// before projection, in memory only, as in kernel/av/av_fix.go.
pub(super) fn upgrade(doc: &mut Value) -> Result<()> {
    let spec = doc["spec"].as_i64().ok_or(INVALID)?;
    if spec >= 5 {
        return Ok(());
    }
    for view in doc["views"].as_array_mut().ok_or(INVALID)? {
        if !view.is_object() {
            return Err(INVALID);
        }
        if spec < 2 {
            let size = number(view, "pageSize", 50)?;
            view["pageSize"] = number(&view["table"], "pageSize", size)?.into();
            if view["table"].is_object() {
                view["table"]["showIcon"] = true.into();
                for key in ["filters", "sorts"] {
                    if rows(&view[key]).is_empty() && !rows(&view["table"][key]).is_empty() {
                        view[key] = view["table"][key].take();
                    }
                }
            }
        }
        if spec < 3 && rows(&view["itemIds"]).is_empty() {
            for (kind, ids) in [("table", "rowIds"), ("gallery", "cardIds")] {
                if !rows(&view[kind][ids]).is_empty() {
                    view["itemIds"] = view[kind][ids].take();
                    break;
                }
            }
        }
        let filters = rows(&view["filters"]);
        if !filters.is_empty()
            && !(filters.len() == 1 && !text(&filters[0]["combination"]).is_empty())
        {
            view["filters"] = json!([{"combination":"and","filters":filters}]);
        }
    }
    Ok(())
}

fn pick(source: &Value, fields: &str) -> Value {
    let mut out = json!({});
    for name in fields.split_ascii_whitespace() {
        if let Some(v) = source.get(name) {
            out[name] = v.clone()
        }
    }
    out
}

fn header(view: &Value) -> Value {
    pick(
        view,
        "id icon name desc hideAttrViewName type pageSize subItemsDisplay",
    )
}

fn layout(view: &Value, table: bool) -> Result<Value> {
    let cfg = &view[text(&view["type"])];
    if !cfg.is_object() {
        return Err(INVALID);
    }
    let mut out = pick(
        view,
        "conditionalColors id icon name desc hideAttrViewName pageSize subItemsDisplay groupFolded groupHidden",
    );
    out["group"] = view["group"].clone();
    out["sorts"] = json!(rows(&view["sorts"]));
    out["filters"] = if rows(&view["filters"]).is_empty() {
        json!([{"column":"","operator":"","value":null,"combination":"and"}])
    } else {
        view["filters"].clone()
    };
    out["showRelationIcon"] = cfg
        .get("showRelationIcon")
        .unwrap_or(&cfg["showIcon"])
        .clone();
    out["showIcon"] = cfg["showIcon"].clone();
    out["wrapField"] = cfg["wrapField"].clone();
    if !table {
        for k in "coverFrom cardAspectRatio cardAspectRatioValue cardSize cardWidth cardLayout fitImage displayFieldName displayEmptyFields coverFromAssetKeyID fillColBackgroundColor".split_ascii_whitespace(){
            if let Some(v)=cfg.get(k){out[k]=v.clone()}
        }
    }
    Ok(out)
}

struct Column<'a> {
    key: &'a Value,
    values: HashMap<&'a str, &'a Value>,
}

fn columns<'a>(all: &'a [Value], view: &Value, table: bool) -> Result<(Vec<Column<'a>>, Value)> {
    let mut fields = all
        .iter()
        .map(|f| (text(&f["key"]["id"]), f))
        .collect::<HashMap<_, _>>();
    let cfg = &view[text(&view["type"])];
    let mut meta = vec![];
    let mut cols = vec![];
    let mut add = |f: &'a Value, config: &Value| -> Result<()> {
        let key = &f["key"];
        let mut m = pick(
            key,
            "id name type icon desc options numberFormat template renderTemplate relation rollup dateFormat date created updated",
        );
        m["wrap"] = (config["wrap"] == true).into();
        m["hidden"] = (config["hidden"] == true).into();
        m["calc"] = config["calc"].clone();
        if table {
            m["pin"] = (config["pin"] == true).into();
            m["width"] = text(&config["width"]).into();
            m["align"] = text(&config["align"]).into();
        } else {
            m["fullRow"] = (config["fullRow"] == true).into();
        }
        meta.push(m);
        let mut values = HashMap::new();
        for val in rows(&f["values"]) {
            if val["type"] != key["type"] {
                return Err(INVALID);
            }
            values.insert(text(&val["blockID"]), val);
        }
        cols.push(Column { key, values });
        Ok(())
    };
    for config in rows(&cfg[if table { "columns" } else { "fields" }]) {
        add(fields.remove(text(&config["id"])).ok_or(INVALID)?, config)?;
    }
    for f in all {
        if fields.contains_key(text(&f["key"]["id"])) {
            add(f, &Value::Null)?
        }
    }
    Ok((cols, Value::Array(meta)))
}

pub(super) fn sort_collections<'a, 'b: 'a>(
    av: &Database,
    view: &Value,
    collections: impl Iterator<Item = &'a mut Vec<&'b str>>,
) -> Result<()> {
    if rows(&view["sorts"]).is_empty() {
        return Ok(());
    }
    let (cols, _) = columns(av.fields(), view, view["type"] == "table")?;
    let mut remaining = 500000usize;
    for items in collections {
        remaining = remaining
            .checked_sub(items.len().saturating_mul(rows(&view["sorts"]).len()))
            .ok_or(LIMIT)?;
        sort_rows(items, &cols, &view["sorts"])?;
    }
    Ok(())
}

// Add-row defaults must use the renderer's comparison and tie-breaking rules
// on the current transaction snapshot, not a second read of the saved AV.
pub(crate) fn sort_av_rows(doc: &Value, view: &Value, ids: &mut [&str]) -> Result<()> {
    if rows(&view["sorts"]).is_empty() {
        return Ok(());
    }
    let (cols, _) = columns(rows(&doc["keyValues"]), view, view["type"] == "table")?;
    sort_rows(ids, &cols, &view["sorts"])
}

fn sort_rows(ids: &mut [&str], columns: &[Column], sorts: &Value) -> Result<()> {
    if rows(sorts).len() > 32 || rows(sorts).len().saturating_mul(ids.len()) > 500_000 {
        return Err(LIMIT);
    }
    for sort in rows(sorts).iter().rev() {
        let id = text(&sort["column"]);
        if id.is_empty() {
            continue;
        }
        let desc = match text(&sort["order"]) {
            "ASC" => false,
            "DESC" => true,
            _ => return Err(UNSUPPORTED),
        };
        let col = columns.iter().find(|c| c.key["id"] == id).ok_or(INVALID)?;
        let kind = text(&col.key["type"]);
        let names = ids
            .iter()
            .filter_map(|s| {
                col.values.get(s).map(|v| {
                    (
                        *s,
                        encoding_rs::GBK
                            .encode(&search::content(v).to_lowercase())
                            .0
                            .into_owned(),
                    )
                })
            })
            .collect::<HashMap<_, _>>();
        ids.sort_by(|a, b| {
            let value = |id: &str| col.values.get(id).copied().unwrap_or(&Value::Null);
            let empty = |id: &&str| match kind {
                "number" | "date" | "created" | "updated" => value(id)[kind]["isNotEmpty"] != true,
                "checkbox" => false,
                _ => names.get(id).is_none_or(Vec::is_empty),
            };
            let emptiness = empty(a).cmp(&empty(b));
            if emptiness != Ordering::Equal {
                return emptiness;
            }
            let cmp = match kind {
                "number" | "date" | "created" | "updated" => {
                    let number = |v: &Value| {
                        if v[kind]["isNotEmpty"] == false {
                            None
                        } else {
                            v[kind]["content"].as_f64()
                        }
                    };
                    number(value(a))
                        .partial_cmp(&number(value(b)))
                        .unwrap_or(Ordering::Equal)
                }
                "checkbox" => {
                    (value(a)[kind]["checked"] == true).cmp(&(value(b)[kind]["checked"] == true))
                }
                _ => names.get(a).cmp(&names.get(b)),
            };
            if desc { cmp.reverse() } else { cmp }
        })
    }
    Ok(())
}

struct Render<'a> {
    db: &'a Connection,
    doc: &'a Value,
    request: &'a Value,
    formulas: crate::av::ApiFormulas<'a>,
    cover: &'a str,
    columns: Vec<Column<'a>>,
    related: HashMap<String, HashMap<String, Value>>,
    table: bool,
    cells: usize,
    bytes: usize,
    target: Value,
}

impl Render<'_> {
    fn cells(&mut self, item: &str) -> Result<Value> {
        self.cells = self.cells.checked_sub(self.columns.len()).ok_or(LIMIT)?;
        let mut cells = Vec::with_capacity(self.columns.len());
        let mut cover = "";
        for col in &self.columns {
            if col.key["id"] == self.cover
                && let Some(c) = col.values.get(item)
            {
                cover = crate::av::api_cover(c).unwrap_or("");
            }
            let kind = text(&col.key["type"]);
            let mut value = match col.values.get(item) {
                _ if kind == "template" => {
                    let content = self
                        .formulas
                        .get(text(&col.key["id"]), item)
                        .unwrap_or("暂不支持此模板");
                    let timestamp = item.get(..14).filter(|_| valid(item)).ok_or(INVALID)?;
                    json!({"id":crate::blocks::new_id(self.db,timestamp)?,"keyID":col.key["id"],"type":kind,"blockID":item,"template":{"content":content}})
                }
                _ if kind == "rollup" => {
                    let rule = &col.key["rollup"];
                    if rule["calc"]["operator"] != "Count all" || !rows(&rule["filters"]).is_empty()
                    {
                        return Err(UNSUPPORTED);
                    }
                    let link = self
                        .columns
                        .iter()
                        .find(|c| {
                            c.key["id"] == rule["relationKeyID"] && c.key["type"] == "relation"
                        })
                        .ok_or(INVALID)?;
                    let count = link
                        .values
                        .get(item)
                        .map_or(0, |c| rows(&c["relation"]["blockIDs"]).len());
                    let mut val = details::empty_cell(self.db, col.key, item)?;
                    val["rollup"] = json!({"contents":[{"type":"number","number":{"content":count,"isNotEmpty":true,"format":"","formattedContent":count.to_string()}}]});
                    val
                }
                Some(v) if kind == "block" => details::normalize(self.db, self.doc, v)?,
                Some(v) => (*v).clone(),
                None => details::empty_cell(self.db, col.key, item)?,
            };
            if kind == "number"
                && value["number"]["isNotEmpty"] == true
                && text(&value["number"]["format"]).is_empty()
                && let Some(n) = value["number"]["content"].as_f64()
            {
                value["number"]["formattedContent"] = n.to_string().into();
            }
            if kind == "relation" {
                let target = self
                    .related
                    .get(text(&col.key["relation"]["avID"]))
                    .ok_or(UNAVAILABLE)?;
                let mut contents = vec![];
                for id in rows(&value["relation"]["blockIDs"]) {
                    let related = target.get(text(id)).ok_or(UNAVAILABLE)?;
                    self.bytes = self
                        .bytes
                        .checked_sub(related.to_string().len())
                        .ok_or(LIMIT)?;
                    contents.push(related.clone())
                }
                value["relation"]["contents"] = Value::Array(contents);
            }
            let mut cell = json!({"id":value["id"],"valueType":kind});
            cell["value"] = value;
            if self.table {
                cell["color"] = text(&cell["value"]["color"]).into();
                cell["bgColor"] = text(&cell["value"]["bgColor"]).into();
            }
            self.bytes = self
                .bytes
                .checked_sub(cell.to_string().len())
                .ok_or(LIMIT)?;
            cells.push(cell)
        }
        let mut row = json!({"id":item});
        row[if self.table { "cells" } else { "values" }] = Value::Array(cells);
        if !self.table {
            row["coverURL"] = cover.into();
            row["coverContent"] = "".into();
        }
        Ok(row)
    }

    fn fill(&mut self, view: &mut Value, ids: &[&str], group: &str) -> Result<()> {
        let paging = &self.request["groupPaging"][group];
        let default = number(view, "pageSize", 50)?;
        let size = number(
            paging,
            "pageSize",
            number(self.request, "pageSize", default)?,
        )?;
        let page = number(paging, "page", number(self.request, "page", 1)?)?;
        let len = ids.len();
        let mut start = (page - 1).saturating_mul(size).min(len);
        let mut end = start.saturating_add(size).min(len);
        if !self.target.is_null()
            && self.target["status"] != "visible"
            && (group.is_empty()
                || text(&self.request["targetGroupID"]).is_empty()
                || self.request["targetGroupID"] == group)
            && let Some(index) = ids.iter().position(|id| self.target["itemID"] == *id)
        {
            if view["groupHidden"] == 0 {
                let window = default.max(200).min(len);
                start = index.saturating_sub(window / 2).min(len - window);
                end = start + window;
                self.target["status"] = "visible".into();
                self.target["index"] = index.into();
                self.target["offset"] = start.into();
                self.target["pageSize"] = view["pageSize"].clone();
                if !group.is_empty() {
                    self.target["groupID"] = group.into()
                }
            } else {
                self.target["status"] = "groupHidden".into()
            }
        }
        let data = ids[start..end]
            .iter()
            .map(|id| self.cells(id))
            .collect::<Result<Vec<_>>>()?;
        view[if self.table { "rows" } else { "cards" }] = Value::Array(data);
        view[if self.table { "rowCount" } else { "cardCount" }] = len.into();
        Ok(())
    }
}

pub(super) fn render(db: &Connection, v: &Value) -> Result<(Value, i64)> {
    let key = required_string(v, "id")?;
    let block = field(v, "blockID")?;
    let view_id = field(v, "viewID")?;
    let query = field(v, "query")?.to_lowercase();
    let target = field(v, "targetItemID")?;
    let ignore = optional_bool(v, "ignoreRows")?;
    let words = query.split_whitespace().collect::<Vec<_>>();
    if words.len() > 64 || query.len() > 4096 || target.len() > 256 || block.len() > 256 {
        return Err(LIMIT);
    }
    if !v["relationContext"].is_null()
        || (!v["temporaryFilters"].is_null()
            && !v["temporaryFilters"].as_array().is_some_and(Vec::is_empty))
        || (!v["temporarySort"].is_null() && !v["temporarySort"].is_object())
        || (!v["groupPaging"].is_null() && !v["groupPaging"].is_object())
    {
        return Err(UNSUPPORTED);
    }
    let catalog = Catalog::read(db)?;
    let mut budget = 64 << 20;
    let av = catalog
        .for_render(db, key, &mut budget)?
        .ok_or(UNAVAILABLE)?;
    if !block.is_empty() && !av.carriers.iter().any(|c| c.id == block) {
        return Err(Error::Api {
            code: -1,
            msg: format!("resolve attribute view carrier: block [{block}] not found"),
            data: Value::Null,
        });
    }
    let view = av.current(block, view_id).map_err(|_| Error::Api {
        code: -1,
        msg: "view not found".to_owned(),
        data: json!({"error":"viewNotFound"}),
    })?;
    let table = match text(&view["type"]) {
        "table" => true,
        "gallery" | "kanban" => false,
        _ => return Err(UNSUPPORTED),
    };
    let mut out = layout(view, table)?;
    if !table && av.doc["spec"].as_u64().is_some_and(|spec| spec < 6) {
        out["cardWidth"] = match out["cardSize"].as_u64() {
            Some(0) => 180,
            Some(2) => 320,
            _ => 260,
        }
        .into();
        out["cardAspectRatioValue"] = crate::av::api_ratio(&out).into();
    }
    if !v["temporarySort"].is_null() {
        out["sorts"] = json!([{"column":field(&v["temporarySort"],"column")?,"order":field(&v["temporarySort"],"order")?}])
    }
    let (columns, meta) = columns(av.fields(), view, table)?;
    out[if table { "columns" } else { "fields" }] = meta;
    let mut related = HashMap::new();
    let mut context = vec![];
    for c in &columns {
        if c.key["type"] != "relation" {
            continue;
        }
        let id = text(&c.key["relation"]["avID"]);
        if !related.contains_key(id) {
            let other = catalog.get(db, id, &mut budget)?.ok_or(UNAVAILABLE)?;
            if other.carriers[0].workspace != av.carriers[0].workspace {
                return Err(UNAVAILABLE);
            }
            let mut values = HashMap::new();
            for val in rows(&other.primary()?["values"]) {
                values.insert(
                    text(&val["blockID"]).to_owned(),
                    details::normalize(db, &other.doc, val)?,
                );
            }
            related.insert(id.to_owned(), values);
        }
        context.push(
            json!({"id":c.key["id"],"name":c.key["name"],"icon":c.key["icon"],"targetAvID":id}),
        );
    }
    let mut order = search::order(&av, view)?;
    let primary = columns
        .iter()
        .find(|c| c.key["type"] == "block")
        .ok_or(INVALID)?;
    order.retain(|id| primary.values.contains_key(id));
    let (mut mask, grouping) = crate::av::api_members(&av.doc, view, &order)?;
    if ignore {
        mask.clear()
    } else if !words.is_empty() {
        let mut matched = HashSet::new();
        for cell in av.fields().iter().flat_map(|kv| rows(&kv["values"])) {
            let content = search::content(cell).to_lowercase();
            if words.iter().all(|w| content.contains(w)) {
                matched.insert(text(&cell["blockID"]));
            }
        }
        mask.retain(|id| matched.contains(id.as_str()))
    }
    order.retain(|id| mask.contains(*id));
    let status = if primary.values.contains_key(target) {
        "filtered"
    } else {
        "itemNotFound"
    };
    let mut render = Render {
        db,
        doc: &av.doc,
        request: v,
        formulas: crate::av::api_formulas(db, &av.doc),
        cover: if out["coverFrom"] == 2 {
            text(&view[text(&view["type"])]["coverFromAssetKeyID"])
        } else {
            ""
        },
        columns,
        related,
        table,
        cells: 65536,
        bytes: MAX * 2,
        target: if target.is_empty() {
            Value::Null
        } else {
            json!({"status":status,"itemID":target,"index":0,"offset":0,"pageSize":0})
        },
    };
    if let Some(grouping) = grouping {
        let cache = rows(&view["groups"])
            .iter()
            .map(|g| (text(&g["id"]), g))
            .collect::<HashMap<_, _>>();
        let mut children = vec![];
        let bytes = out.to_string().len();
        if bytes.saturating_mul(grouping.groups.len()) > MAX {
            return Err(LIMIT);
        }
        for g in grouping.groups {
            let stored = cache.get(g.id.as_str()).ok_or(UNSUPPORTED)?;
            let mut child = out.clone();
            for prop in ["desc", "icon", "hideAttrViewName"] {
                child[prop] = stored[prop].clone();
            }
            child["id"] = g.id.clone().into();
            child["group"] = Value::Null;
            child["groupValue"] = stored["groupVal"].clone();
            child["groupKey"] = stored["groupKey"].clone();
            child["groupFolded"] = g.folded.into();
            child["name"] = if g.empty {
                format!("Field [{}] is empty", grouping.name)
            } else {
                g.label
            }
            .into();
            let mut ids = g
                .rows
                .iter()
                .map(String::as_str)
                .filter(|id| mask.contains(*id))
                .collect::<Vec<_>>();
            child["groupHidden"] = if stored["groupHidden"] == 2 {
                2
            } else {
                i32::from(g.hidden || (grouping.hide_empty && ids.is_empty()))
            }
            .into();
            sort_rows(&mut ids, &render.columns, &child["sorts"])?;
            render.fill(&mut child, &ids, &g.id)?;
            children.push(child);
        }
        out["groups"] = Value::Array(children);
        out[if table { "rows" } else { "cards" }] = json!([]);
        out[if table { "rowCount" } else { "cardCount" }] = order.len().into();
    } else {
        sort_rows(&mut order, &render.columns, &out["sorts"])?;
        render.fill(&mut out, &order, "")?;
    }
    let mut colors = (1..=14).map(|i| i.to_string()).collect::<Vec<_>>();
    let mut used = BTreeSet::new();
    for color in rows(&av.doc["customColors"]) {
        colors.push(color["index"].to_string())
    }
    for option in av.fields().iter().flat_map(|f| rows(&f["key"]["options"])) {
        if let Ok(i @ 15..=78) = text(&option["color"]).parse::<u8>() {
            used.insert(i);
        }
    }
    let mut data = json!({"name":av.doc["name"],"id":key,"customColors":av.doc["customColors"],"colorOrder":colors,"usedCustomColorIndexes":used,"viewType":view["type"],"viewID":view["id"],"views":av.views().iter().map(header).collect::<Vec<_>>(),"isMirror":av.carriers.len()>1,"newItemTemplates":av.doc["newItemTemplates"],"defaultTemplateID":text(&av.doc["defaultTemplateID"]),"contextFilter":null,"contextFilterFields":context});
    data["view"] = out;
    if !render.target.is_null() {
        data["target"] = render.target
    }
    Ok((data, av.revision))
}
