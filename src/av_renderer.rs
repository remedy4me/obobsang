//! Translate native renderer operations into the same validated editor
//! mutations used by local AV tools, under the caller's immediate transaction.
use super::*;
#[path = "av_renderer_defaults.rs"]
mod defaults;
#[path = "av_renderer_order.rs"]
mod order;
pub(crate) use order::api_order;
#[path = "av_renderer_groups.rs"]
mod presentation;
#[path = "av_renderer_settings.rs"]
mod settings;
use crate::api::valid;
pub(crate) use defaults::api_defaults;
const BAD: Error = Error::Invalid("此数据库操作的值、范围或配置不受支持");

fn native(v: &Value) -> Result<&str> {
    v.as_str().filter(|s| valid(s)).ok_or(BAD)
}
fn field<'a>(doc: &'a Value, id: &str) -> Result<&'a Value> {
    array(&doc["keyValues"])
        .iter()
        .find(|kv| kv["key"]["id"] == id)
        .ok_or(BAD)
}
fn primary(doc: &Value) -> Result<&Value> {
    array(&doc["keyValues"])
        .iter()
        .find(|kv| kv["key"]["type"] == "block")
        .ok_or(BAD)
}

#[path = "av_renderer_rich.rs"]
mod rich;
pub(crate) use rich::primary_dom;

fn input_cells(op: &Value) -> &[Value] {
    if op["action"] == "updateAttrViewCells" {
        array(&op["cellUpdates"])
    } else {
        std::slice::from_ref(op)
    }
}

fn patch_sources(doc: &mut Value, op: &Value, restore: bool) -> Result<()> {
    for cell in input_cells(op)
        .iter()
        .filter(|c| matches!(text(&c["data"]["type"]), "text" | "block"))
    {
        let key = doc["keyValues"]
            .as_array_mut()
            .ok_or(BAD)?
            .iter_mut()
            .find(|kv| kv["key"]["id"] == cell["keyID"])
            .ok_or(BAD)?;
        let Some(value) = key["values"]
            .as_array_mut()
            .and_then(|v| v.iter_mut().find(|c| c["blockID"] == cell["rowID"]))
        else {
            if restore {
                return Err(BAD);
            }
            continue;
        };
        let kind = text(&cell["data"]["type"]);
        let dest = &mut value[kind];
        if restore {
            let incoming = &cell["data"][kind];
            let rich = if kind == "block" {
                rich::primary_source(incoming)?
            } else {
                incoming["rich"].clone()
            };
            if !rich.is_null() {
                dest["rich"] = rich
            }
        } else if !dest["rich"].is_null() {
            rich::literal_rich(dest)?;
            dest.as_object_mut().ok_or(BAD)?.remove("rich");
        }
    }
    Ok(())
}

fn cell_data(kind: &str, data: &Value) -> Result<String> {
    if data["type"] != kind {
        return Err(BAD);
    }
    let v = &data[kind];
    match kind {
        "text" | "phone" | "email" | "url" | "block" => {
            if kind == "text" {
                rich::literal_rich(v)?
            }
            if kind != "block"
                && (kind != "text" && !v["rich"].is_null() || !text(&v["richBlockDOM"]).is_empty())
            {
                return Err(BAD);
            }
            Ok(v["content"].as_str().ok_or(BAD)?.to_owned())
        }
        "number" => {
            if !v["isNotEmpty"].as_bool().ok_or(BAD)? {
                Ok(String::new())
            } else {
                Ok(v["content"].as_f64().ok_or(BAD)?.to_string())
            }
        }
        "checkbox" => Ok(v["checked"].as_bool().ok_or(BAD)?.to_string()),
        "select" | "mSelect" => {
            let names = data["mSelect"]
                .as_array()
                .ok_or(BAD)?
                .iter()
                .map(|c| c["content"].as_str().ok_or(BAD))
                .collect::<Result<Vec<_>>>()?;
            Ok(json!(names).to_string())
        }
        "date" => {
            let has = v["isNotEmpty"].as_bool().ok_or(BAD)?;
            let end = v["hasEndDate"] == true;
            if end != (v["isNotEmpty2"] == true) || end && !has {
                return Err(BAD);
            }
            Ok(
                json!({"start":if has{Some(v["content"].as_i64().ok_or(BAD)?)}else{None},
                "end":if end{Some(v["content2"].as_i64().ok_or(BAD)?)}else{None},
                "date_only":v["isNotTime"].as_bool().ok_or(BAD)?})
                .to_string(),
            )
        }
        _ => Err(BAD),
    }
}

fn edits(doc: &Value, view: &Value, op: &Value) -> Result<Vec<CellEdit>> {
    let input = input_cells(op);
    let titles = array(&primary(doc)?["values"]);
    if input.is_empty()
        || input.len() > 4096
        || input
            .len()
            .saturating_mul(titles.len() + array(&doc["keyValues"]).len())
            > 4_000_000
    {
        return Err(BAD);
    }
    let visible = filter::evaluate(doc, view)?;
    let mut edits = vec![];
    for c in input {
        let row = native(&c["rowID"])?;
        let column = native(&c["keyID"])?;
        let kv = field(doc, column)?;
        let kind = text(&kv["key"]["type"]);
        let data = &c["data"];
        if !visible.contains(row)
            || !text(&data["keyID"]).is_empty() && data["keyID"] != column
            || !text(&data["blockID"]).is_empty() && data["blockID"] != row
            || !text(&kv["key"]["renderTemplate"]).is_empty()
        {
            return Err(BAD);
        }
        if let Some(old) = array(&kv["values"]).iter().find(|v| v["blockID"] == row) {
            if !text(&c["id"]).is_empty() && c["id"] != old["id"]
                || !text(&data["id"]).is_empty() && data["id"] != old["id"]
            {
                return Err(Error::Conflict);
            }
            if kind == "block"
                && (old["isDetached"] != true
                    || data.get("isDetached").is_some_and(|flag| flag != true)
                    || data["block"]
                        .get("id")
                        .is_some_and(|id| id != "" && id != row)
                    || !text(&old["block"]["id"]).is_empty() && old["block"]["id"] != row)
            {
                return Err(BAD);
            }
        } else if kind == "block" {
            return Err(BAD);
        }
        edits.push(CellEdit {
            column: column.into(),
            row: row.into(),
            text: cell_data(kind, data)?,
        });
    }
    Ok(edits)
}

fn position<T>(items: &[T], previous: &str, id: impl Fn(&T) -> &str) -> Result<usize> {
    if previous.is_empty() {
        Ok(0)
    } else {
        items
            .iter()
            .position(|s| id(s) == previous)
            .map(|i| i + 1)
            .ok_or(BAD)
    }
}

fn layout(doc: &mut Value, index: usize, op: &Value) -> Result<()> {
    fields::check(doc)?;
    let before = fields::checked_settings(doc, &doc["views"][index])?;
    let mut items = before
        .iter()
        .map(|f| Placement {
            id: f.id.clone(),
            name: f.name.clone(),
            hidden: f.hidden,
        })
        .collect::<Vec<_>>();
    let id = native(&op["id"])?;
    let i = items.iter().position(|c| c.id == id).ok_or(BAD)?;
    match text(&op["action"]) {
        "sortAttrViewCol" => {
            let moved = items.remove(i);
            let at = position(&items, text(&op["previousID"]), |f| &f.id)?;
            items.insert(at, moved)
        }
        "setAttrViewColHidden" => items[i].hidden = op["data"].as_bool().ok_or(BAD)?,
        "updateAttrViewCol" if op["type"] == before[i].kind => {
            items[i].name = checked_name(text(&op["name"]))?.to_owned()
        }
        _ => return Err(BAD),
    }
    fields::apply_layout(doc, index, items, &before)?;
    Ok(())
}

fn appearance(view: &mut Value, op: &Value) -> Result<()> {
    let kind = text(&view["type"]).to_owned();
    let prop = if kind == "table" { "columns" } else { "fields" };
    let columns = view[&kind][prop].as_array_mut().ok_or(BAD)?;
    if op["action"] == "setAttrViewColPin" && kind == "table" {
        let id = native(&op["id"])?;
        let pin = op["data"].as_bool().ok_or(BAD)?;
        if !columns.iter().any(|c| c["id"] == id) {
            return Err(BAD);
        }
        for c in columns {
            c["pin"] = (pin && c["id"] == id).into()
        }
        return Ok(());
    }
    let mut change = |id: &str, value: &Value| -> Result<()> {
        let column = columns.iter_mut().find(|c| c["id"] == id).ok_or(BAD)?;
        match text(&op["action"]) {
            "setAttrViewColWidth" | "setAttrViewColsWidth" if kind == "table" => {
                let width = value.as_str().ok_or(BAD)?;
                if !width.is_empty()
                    && !width
                        .strip_suffix("px")
                        .and_then(|s| s.parse::<f64>().ok())
                        .is_some_and(|n| (1.0..=4096.).contains(&n))
                {
                    return Err(BAD);
                }
                column["width"] = value.clone();
            }
            "setAttrViewColAlign"
                if kind == "table"
                    && matches!(value.as_str(), Some("" | "left" | "center" | "right"))
                    && fields::canonical(column, &["align"]) =>
            {
                column["align"] = value.clone()
            }
            "setAttrViewColWrap" => column["wrap"] = value.as_bool().ok_or(BAD)?.into(),
            _ => return Err(BAD),
        }
        Ok(())
    };
    if op["action"] == "setAttrViewColsWidth" {
        let map = op["data"]
            .as_object()
            .filter(|m| !m.is_empty() && m.len() <= 1024)
            .ok_or(BAD)?;
        for (k, v) in map {
            change(k, v)?
        }
        Ok(())
    } else {
        change(native(&op["id"])?, &op["data"])
    }
}

fn check_sorts(doc: &Value, data: &Value) -> Result<()> {
    let mut seen = HashSet::new();
    for sort in data.as_array().filter(|a| a.len() <= 32).ok_or(BAD)? {
        let col = native(&sort["column"])?;
        let kind = text(&field(doc, col)?["key"]["type"]);
        if !seen.insert(col)
            || !matches!(text(&sort["order"]), "ASC" | "DESC")
            || !matches!(
                kind,
                "text" | "block" | "phone" | "url" | "email" | "number" | "checkbox"
            )
            || sort
                .as_object()
                .ok_or(BAD)?
                .keys()
                .any(|k| k != "column" && k != "order")
        {
            return Err(BAD);
        }
    }
    Ok(())
}

fn sorts(doc: &mut Value, index: usize, data: &Value) -> Result<()> {
    let previous = &doc["views"][index]["sorts"];
    if !previous.is_null() {
        check_sorts(doc, previous)?;
    }
    check_sorts(doc, data)?;
    let view = &mut doc["views"][index];
    let kind = text(&view["type"]).to_owned();
    if !array(&view[&kind]["sorts"]).is_empty() {
        return Err(BAD);
    }
    view["sorts"] = data.clone();
    Ok(())
}

impl Store {
    fn renderer_insert(
        &self,
        file: i64,
        workspace: i64,
        doc: &mut Value,
        index: usize,
        op: &Value,
    ) -> Result<Value> {
        let selected = &doc["views"][index];
        let name = text(&selected["id"]);
        if !can_insert(doc, Some(name)) {
            return Err(BAD);
        }
        rows::orders_ok(doc)?;
        let now: i64 = self.0.query_row(
            "SELECT CAST(unixepoch('subsec')*1000 AS INTEGER)",
            [],
            |r| r.get(0),
        )?;
        let stamp = blocks::stamp(&self.0)?;
        let group_id = text(&op["groupID"]);
        let previous = text(&op["previousID"]);
        let matched = rows::default_matches(self, workspace, file, doc, selected, &HashMap::new())?;
        let defaults = defaults::row_values(doc, selected, group_id, previous, matched, now)?;
        let sources = op["srcs"]
            .as_array()
            .filter(|a| !a.is_empty() && a.len() <= 256)
            .ok_or(BAD)?;
        let order = array(&primary(doc)?["values"])
            .iter()
            .map(|v| v["blockID"].clone())
            .collect::<Vec<_>>();
        let mut ids = order
            .iter()
            .map(|s| text(s).to_owned())
            .collect::<HashSet<_>>();
        ids.insert(text(&doc["id"]).to_owned());
        for v in array(&doc["views"]) {
            ids.insert(text(&v["id"]).to_owned());
        }
        for kv in array(&doc["keyValues"]) {
            ids.insert(text(&kv["key"]["id"]).to_owned());
            ids.extend(
                array(&kv["values"])
                    .iter()
                    .map(|v| text(&v["id"]).to_owned()),
            );
        }
        let mut inserted = vec![];
        if sources.len().saturating_mul(array(&doc["keyValues"]).len()) > 65536
            || sources
                .len()
                .saturating_mul(json!(defaults).to_string().len())
                > 8 << 20
        {
            return Err(BAD);
        }
        let mut collision=self.0.prepare_cached("SELECT 1 FROM source_blocks s JOIN notes n ON n.id=s.note JOIN books b ON n.book=b.id WHERE b.workspace=?1 AND s.block=?2 LIMIT 1")?;
        for src in sources {
            let row = native(&src["itemID"])?;
            native(&src["id"])?;
            let title = src["content"].as_str().ok_or(BAD)?;
            if !ids.insert(row.to_owned())
                || src["isDetached"] != true
                || title.len() > 4096
                || title.contains(['\0', '\r', '\n'])
                || collision.exists((workspace, row))?
                || src
                    .as_object()
                    .ok_or(BAD)?
                    .keys()
                    .any(|k| !matches!(k.as_str(), "itemID" | "id" | "content" | "isDetached"))
            {
                return Err(BAD);
            }
            inserted.push(json!(row));
            for kv in doc["keyValues"].as_array_mut().ok_or(BAD)? {
                let key = &kv["key"];
                let kind = text(&key["type"]);
                if kind != "block"
                    && !(kind == "date" && key["date"]["autoFillNow"] == true)
                    && !defaults.contains_key(text(&key["id"]))
                {
                    continue;
                }
                let mut value = json!({"id":blocks::new_id(&self.0,&stamp)?,"keyID":key["id"],"blockID":row,"type":kind,"createdAt":now,"updatedAt":now});
                if kind == "block" {
                    value["isDetached"] = true.into();
                    value["block"] = json!({"content":title,"created":now,"updated":now});
                } else if kind == "date" && key["date"]["autoFillNow"] == true {
                    value["date"] = json!({"content":now,"isNotEmpty":true,"content2":0,"hasEndDate":false,"isNotEmpty2":false,"isNotTime":key["date"]["fillSpecificTime"]!=true,"formattedContent":""});
                } else if let Some(init) = defaults.get(text(&key["id"])) {
                    let slot = if kind == "select" { "mSelect" } else { kind };
                    if slot != "mSelect" || !array(&init[slot]).is_empty() {
                        value[slot] = init[slot].clone();
                    }
                } else {
                    continue;
                }
                if kv["values"].is_null() {
                    kv["values"] = json!([])
                }
                kv["values"].as_array_mut().ok_or(BAD)?.push(value);
            }
        }
        let spec = doc["spec"].as_u64().ok_or(BAD)?;
        let mut changed = HashSet::new();
        for (i, v) in doc["views"]
            .as_array_mut()
            .ok_or(BAD)?
            .iter_mut()
            .enumerate()
        {
            let mut current = row_order(v).to_vec();
            let seen = current.iter().map(text).collect::<HashSet<_>>();
            let missing = order
                .iter()
                .filter(|id| !seen.contains(text(id)))
                .cloned()
                .collect::<Vec<_>>();
            current.extend(missing);
            let at = if i == index {
                position(&current, text(&op["previousID"]), text)?
            } else {
                current.len()
            };
            current.splice(at..at, inserted.iter().cloned());
            rows::replace_order(v, current, spec)?;
            if let Some(field) = v["group"]["field"].as_str() {
                changed.insert(field.to_owned());
            }
        }
        group_write::refresh(&self.0, doc, &changed)?;
        if !group_id.is_empty() {
            let group = doc["views"][index]["groups"]
                .as_array_mut()
                .ok_or(BAD)?
                .iter_mut()
                .find(|g| g["id"] == group_id)
                .ok_or(BAD)?;
            let order = group["groupItemIds"].as_array_mut().ok_or(BAD)?;
            let expected = order.len();
            order.retain(|id| !inserted.contains(id));
            if order.len() + inserted.len() != expected {
                return Err(BAD);
            }
            let at = position(order, previous, text)?;
            order.splice(at..at, inserted.iter().cloned());
        }
        Ok(json!({"insertedItemIDs":inserted,"existingItemIDs":null}))
    }
}

impl Store {
    pub(crate) fn renderer_av_op(
        &self,
        file: i64,
        revision: i64,
        view: &str,
        op: &Value,
    ) -> Result<(i64, Value)> {
        if self.0.is_autocommit() {
            return Err(BAD);
        }
        let (workspace, mut doc) = self.field_source(file, revision)?;
        let index = writable_view_index(&doc, view)?;
        let selected = &doc["views"][index];
        if !matches!(text(&selected["type"]), "table" | "gallery" | "kanban")
            || doc["subItems"]["enabled"] == true
            || array(&doc["automations"]["rules"])
                .iter()
                .any(|r| r["enabled"] != false)
        {
            return Err(BAD);
        }
        let action = text(&op["action"]);
        let mut result = Value::Null;
        let mut next = revision.checked_add(1).ok_or(BAD)?;
        match action {
            "updateAttrViewCell" | "updateAttrViewCells" => {
                let changes = edits(&doc, selected, op)?;
                let changed = changes
                    .iter()
                    .map(|edit| edit.row.clone())
                    .collect::<HashSet<_>>();
                patch_sources(&mut doc, op, false)?;
                let now = self.apply_table_edits(&mut doc, changes)?;
                patch_sources(&mut doc, op, true)?;
                let titles = doc["keyValues"]
                    .as_array_mut()
                    .ok_or(BAD)?
                    .iter_mut()
                    .find(|kv| kv["key"]["type"] == "block")
                    .ok_or(BAD)?;
                for title in titles["values"].as_array_mut().ok_or(BAD)? {
                    if changed.contains(text(&title["blockID"])) {
                        title["updatedAt"] = now.into();
                        title["block"]["updated"] = now.into();
                    }
                }
            }
            "insertAttrViewBlock" => {
                result = self.renderer_insert(file, workspace, &mut doc, index, op)?
            }
            "sortAttrViewRow" if !op["data"].is_null() => order::apply(&mut doc, index, op)?,
            "sortAttrViewRow"
                if !text(&op["groupID"]).is_empty() || !text(&op["targetGroupID"]).is_empty() =>
            {
                self.move_group_card(
                    workspace,
                    file,
                    &mut doc,
                    index,
                    BoardMove {
                        row: native(&op["id"])?.into(),
                        from: native(&op["groupID"])?.into(),
                        to: native(&op["targetGroupID"])?.into(),
                        after: text(&op["previousID"]).into(),
                    },
                )?;
            }
            "removeAttrViewBlock" | "sortAttrViewRow" => {
                let moving = action == "sortAttrViewRow";
                let ids = if moving {
                    std::slice::from_ref(&op["id"])
                } else {
                    array(&op["srcIDs"])
                };
                if ids.is_empty()
                    || ids.len() > 32
                    || doc.to_string().len().saturating_mul(ids.len()) > 16 << 20
                {
                    return Err(BAD);
                }
                next = revision;
                for id in ids {
                    let operation = if moving {
                        RowOperation::Move {
                            after: text(&op["previousID"]).to_owned(),
                        }
                    } else {
                        RowOperation::Remove
                    };
                    self.renderer_change_row(
                        file,
                        next,
                        RowChange {
                            view: view.into(),
                            row: native(id)?.into(),
                            operation,
                            versions: Default::default(),
                        },
                    )?;
                    next = next.checked_add(1).ok_or(BAD)?;
                }
                return Ok((next, result));
            }
            "removeAttrViewCol" => {
                self.renderer_change_field(
                    file,
                    revision,
                    FieldChange::Delete {
                        field: native(&op["id"])?.into(),
                    },
                )?;
                return Ok((next, result));
            }
            "addAttrViewCol" => {
                fields::check(&doc)?;
                let kind = text(&op["type"]);
                let prev = text(&op["previousID"]);
                if !fields::TYPES.contains(&kind) || !text(&op["format"]).is_empty() {
                    return Err(BAD);
                }
                if !prev.is_empty() {
                    field(&doc, prev)?;
                }
                fields::append(
                    &mut doc,
                    fields::key(native(&op["id"])?, text(&op["name"]), kind)?,
                    Some(prev),
                )?;
            }
            "updateAttrViewColOptions" => {
                options::renderer_options(&self.0, &mut doc, native(&op["id"])?, &op["data"])?;
            }
            "setAttrViewName" if op["id"] == doc["id"] => {
                let name = op["data"].as_str().ok_or(BAD)?;
                if name.len() > 4096 || name.chars().any(char::is_control) {
                    return Err(BAD);
                }
                doc["name"] = name.into();
            }
            "sortAttrViewCol" | "setAttrViewColHidden" | "updateAttrViewCol" => {
                layout(&mut doc, index, op)?
            }
            "setAttrViewGroup"
            | "removeAttrViewGroup"
            | "foldAttrViewGroup"
            | "foldAttrViewGroups"
            | "hideAttrViewGroup"
            | "hideAttrViewAllGroups"
            | "sortAttrViewGroup" => presentation::apply(&self.0, &mut doc, index, op)?,
            "setAttrViewColAlign"
            | "setAttrViewColWidth"
            | "setAttrViewColsWidth"
            | "setAttrViewColWrap"
            | "setAttrViewColPin" => appearance(&mut doc["views"][index], op)?,
            "setAttrViewSorts" => sorts(&mut doc, index, &op["data"])?,
            "setAttrViewFilters" => {
                let catalog = self.filter_catalog(workspace, file, &doc)?;
                if !filter_write::editable(&doc, selected, &catalog) {
                    return Err(BAD);
                }
                if has_filters(selected) {
                    filter_write::normalize(
                        &doc,
                        selected["filters"].clone(),
                        &catalog,
                        Some(&HashMap::new()),
                    )?;
                    filter::evaluate(&doc, selected)?;
                }
                let filters = filter_write::normalize(
                    &doc,
                    op["data"].clone(),
                    &catalog,
                    Some(&HashMap::new()),
                )?;
                let kind = text(&selected["type"]);
                if !array(&selected[kind]["filters"]).is_empty() {
                    return Err(BAD);
                }
                doc["views"][index]["filters"] = filters;
                filter::evaluate(&doc, &doc["views"][index])?;
            }
            _ => settings::apply(&mut doc, index, op)?,
        }
        if doc["spec"].as_i64().is_some_and(|s| s >= 2) {
            for view in doc["views"].as_array_mut().ok_or(BAD)? {
                if view["pageSize"].as_i64().unwrap_or_default() <= 0 {
                    view["pageSize"] = 50.into()
                }
            }
        }
        self.write_table(file, revision, &doc)?;
        Ok((next, result))
    }
}
