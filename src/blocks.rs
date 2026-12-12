use crate::{Draft, Error, Result, Store, check, siyuan};
use rusqlite::{Connection, params};
use serde::Deserialize;
use serde_json::{Value, json};

// Lute ast.Node.IsBlock: table rows, inline nodes and fence markers are not
// blocks even if a file happens to provide IDs for them.
pub(crate) fn is_block(n: &Value) -> bool {
    matches!(
        n["Type"].as_str().unwrap_or_default(),
        "NodeDocument"
            | "NodeParagraph"
            | "NodeHeading"
            | "NodeThematicBreak"
            | "NodeBlockquote"
            | "NodeList"
            | "NodeListItem"
            | "NodeHTMLBlock"
            | "NodeCodeBlock"
            | "NodeTable"
            | "NodeMathBlock"
            | "NodeFootnotesDefBlock"
            | "NodeFootnotesDef"
            | "NodeToC"
            | "NodeYamlFrontMatter"
            | "NodeBlockQueryEmbed"
            | "NodeKramdownBlockIAL"
            | "NodeSuperBlock"
            | "NodeGitConflict"
            | "NodeAudio"
            | "NodeVideo"
            | "NodeIFrame"
            | "NodeWidget"
            | "NodeAttributeView"
            | "NodeCustomBlock"
            | "NodeCallout"
            | "NodeTabs"
            | "NodeTabItem"
            | "NodeMindmap"
            | "NodeMindmapItem"
    )
}

#[derive(Debug, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Edit {
    SourceBlock {
        path: Vec<usize>,
        block: Option<String>,
        value: crate::source_block::Source,
    },
    Slash {
        path: Vec<usize>,
        command: crate::slash::Command,
    },
    InlineObject {
        patch: crate::inline_object::Patch,
    },
    Outline {
        path: Vec<usize>,
        change: crate::outline_edit::Action,
    },
    PasteRich {
        insertion: crate::clipboard::Insertion,
    },
    Math {
        edit: crate::math_edit::MathEdit,
    },
    FormatBlocks {
        first: Vec<usize>,
        start: usize,
        last: Vec<usize>,
        end: usize,
        style: String,
    },
    SplitBlock {
        path: Vec<usize>,
        offset: usize,
    },
    SplitNested {
        path: Vec<usize>,
        offset: usize,
    },
    JoinNested {
        path: Vec<usize>,
    },
    JoinPrevious {
        index: usize,
    },
    FormatRange {
        parent: Vec<usize>,
        first: usize,
        start: usize,
        last: usize,
        end: usize,
        style: String,
    },
    Table {
        edit: crate::table_edit::TableEdit,
    },
    ToggleTask {
        block: String,
        checked: bool,
    },
    Format {
        path: Vec<usize>,
        start: usize,
        end: usize,
        style: String,
    },
    Bookmark {
        index: Option<usize>,
        label: String,
    },
    Tag {
        index: usize,
        label: String,
    },
    Text {
        path: Vec<usize>,
        text: String,
    },
    InsertInline {
        parent: Vec<usize>,
        index: usize,
        text: String,
    },
    Insert {
        index: usize,
        text: String,
        level: u8,
    },
    Move {
        index: usize,
        to: usize,
    },
    Delete {
        index: usize,
    },
    Heading {
        index: usize,
        level: u8,
    },
    Reference {
        index: usize,
        target: String,
        label: String,
    },
}
fn invalid() -> Error {
    Error::Invalid("块路径无效或不支持此操作")
}
pub(crate) fn stamp(db: &Connection) -> Result<String> {
    Ok(db.query_row(
        "SELECT strftime('%Y%m%d%H%M%S','now','localtime')",
        [],
        |r| r.get(0),
    )?)
}
pub(crate) fn new_id(db: &Connection, now: &str) -> Result<String> {
    let suffix: String = db.query_row("SELECT lower(substr(hex(randomblob(5)),1,7))", [], |r| {
        r.get(0)
    })?;
    Ok(format!("{now}-{suffix}"))
}
pub(crate) fn level(block: &mut Value, n: u8) -> Result<()> {
    if n > 6
        || !matches!(
            block["Type"].as_str(),
            Some("NodeParagraph" | "NodeHeading")
        )
    {
        return Err(invalid());
    }
    if n == 0 {
        block["Type"] = json!("NodeParagraph");
        block.as_object_mut().unwrap().remove("HeadingLevel");
    } else {
        block["Type"] = json!("NodeHeading");
        block["HeadingLevel"] = json!(n);
    }
    Ok(())
}
pub(crate) fn paragraph(db: &Connection, now: &str, text: &str) -> Result<Value> {
    let id = new_id(db, now)?;
    Ok(
        json!({"ID":id,"Type":"NodeParagraph","Properties":{"id":id,"updated":now},
   "Children":[{"Type":"NodeText","Data":text}]}),
    )
}
pub(crate) fn touch(node: &mut Value, now: &str) -> Result<()> {
    if node.get("ID").is_some() {
        if !node["Properties"].is_null() && !node["Properties"].is_object() {
            return Err(invalid());
        }
        node["Properties"]["updated"] = json!(now);
    }
    Ok(())
}

fn edit_text(root: &mut Value, path: &[usize], text: &str, now: &str) -> Result<()> {
    if path.is_empty() || path.len() > 64 || text.contains('\0') {
        return Err(invalid());
    }
    let mut node = root;
    for &index in path {
        node = node
            .get_mut("Children")
            .and_then(|c| c.get_mut(index))
            .ok_or_else(invalid)?;
        touch(node, now)?;
    }
    match node["Type"].as_str() {
        Some("NodeText" | "NodeCodeBlockCode" | "NodeCodeSpanContent") => {
            node["Data"] = json!(text)
        }
        Some("NodeTextMark")
            if node["TextMarkTextContent"].is_string()
                && !siyuan::inline_math(node)
                && node.get("TextMarkInlineMathContent").is_none() =>
        {
            node["TextMarkTextContent"] = json!(siyuan::encode_mark(text))
        }
        Some("NodeParagraph" | "NodeHeading")
            if node["Children"].is_null()
                || node["Children"].as_array().is_some_and(Vec::is_empty) =>
        {
            node["Children"] = json!([{"Type":"NodeText","Data":text}])
        }
        _ => return Err(invalid()),
    }
    Ok(())
}

// Lute stores the byte between the brackets in newer documents. Older
// documents may only have the boolean, the literal Data, or an empty marker.
fn task_state(item: &mut Value, checked: bool) -> Result<()> {
    if item["Type"] != "NodeListItem"
        || (!item["ListData"].is_null() && !item["ListData"].is_object())
    {
        return Err(invalid());
    }
    let is_task = item["ListData"]["Typ"] == 3 || item["ListData"]["Checked"].is_boolean();
    let children = item["Children"].as_array_mut().ok_or_else(invalid)?;
    let mut positions = children
        .iter()
        .enumerate()
        .filter_map(|(i, child)| (child["Type"] == "NodeTaskListItemMarker").then_some(i));
    let index = match (positions.next(), positions.next()) {
        (Some(index), None) => index,
        (None, None) if is_task => {
            children.insert(0, json!({"Type":"NodeTaskListItemMarker"}));
            0
        }
        _ => return Err(invalid()),
    };
    let marker = &mut children[index];
    // A checkbox cannot represent custom states such as [-] or [!]. Do
    // not erase those, even if the caller attempts an ordinary check.
    if (!marker["TaskListItemMarker"].is_null()
        && !matches!(
            marker["TaskListItemMarker"].as_u64(),
            Some(0 | 32 | 88 | 120)
        ))
        || (!marker["Data"].is_null()
            && !matches!(marker["Data"].as_str(), Some("" | "[ ]" | "[x]" | "[X]")))
    {
        return Err(Error::Invalid("此任务使用自定义标记，无法用复选框修改"));
    }
    marker["TaskListItemMarker"] = json!(if checked { b'X' } else { b' ' });
    marker["TaskListItemChecked"] = json!(checked);
    marker["Data"] = json!(if checked { "[X]" } else { "[ ]" });
    item["ListData"]["Checked"] = json!(checked);
    if item["ListData"]["Typ"].is_null() {
        item["ListData"]["Typ"] = json!(3);
    }
    Ok(())
}

// Target the list item's own ID, even when nested. Never propagate a task
// state to another item. Reject duplicate IDs instead of guessing a target.
fn toggle_task(node: &mut Value, block: &str, checked: bool, now: &str) -> Result<bool> {
    let mut found = node["ID"] == block;
    if found {
        task_state(node, checked)?;
    }
    if let Some(children) = node.get_mut("Children").and_then(Value::as_array_mut) {
        for child in children {
            if toggle_task(child, block, checked, now)? {
                if found {
                    return Err(Error::Invalid("存在重复的任务块 ID"));
                }
                found = true;
            }
        }
    }
    if found {
        touch(node, now)?
    }
    Ok(found)
}

impl Store {
    /// The WebView edits visible text. Keep serialized sources, including rich
    /// title JSON and rich cell Kramdown, opaque and untouched.
    pub fn display_document(&self, id: i64, revision: i64) -> Result<Value> {
        fn decode(node: &mut Value) {
            if node.get("TableCellRich").is_some() {
                node["_sourceFields"] = json!(crate::table_edit::source_fields(node));
            }
            if let Some(Value::String(bookmark)) = node
                .get_mut("Properties")
                .and_then(|props| props.get_mut("bookmark"))
            {
                *bookmark = crate::attributes::decode(bookmark);
            }
            if node["Type"] == "NodeTextMark" {
                // Present external link metadata as visible values too, so
                // copying a saved URL does not escape its query twice.
                // Leave local asset keys untouched for exact path matching.
                let external = node["TextMarkAHref"].as_str().is_some_and(|href| {
                    ["https://", "http://", "mailto:"]
                        .iter()
                        .any(|prefix| href.starts_with(prefix))
                });
                for key in ["TextMarkTextContent", "TextMarkInlineMathContent"]
                    .into_iter()
                    .chain(
                        external
                            .then_some(["TextMarkAHref", "TextMarkATitle"])
                            .into_iter()
                            .flatten(),
                    )
                {
                    if let Some(Value::String(text)) = node.get_mut(key)
                        && text.contains('&')
                    {
                        *text = siyuan::decode_entities(text);
                    }
                }
            }
            if let Some(Value::Array(children)) = node.get_mut("Children") {
                for child in children {
                    decode(child);
                }
            }
        }
        let mut doc = self.document(id, revision)?;
        decode(&mut doc);
        Ok(doc)
    }

    pub fn document(&self, id: i64, revision: i64) -> Result<Value> {
        self.read_document(id, revision, true)
    }

    // Callers writing a new revision can defer initialization until that
    // write. This preserves the previous, unstructured revision in history.
    pub(crate) fn read_document(
        &self,
        id: i64,
        revision: i64,
        initialize_plain: bool,
    ) -> Result<Value> {
        self.document_inner(id, revision, initialize_plain, None)
    }

    // Only the explicit current-copy exporter reads closed documents. Do
    // not materialise a draft in the database as a side effect of export.
    pub(crate) fn document_inner(
        &self,
        id: i64,
        revision: i64,
        initialize_plain: bool,
        closed_export_key: Option<&str>,
    ) -> Result<Value> {
        let (structure, source_id, title, body, current): (
            Option<String>,
            Option<String>,
            String,
            String,
            i64,
        ) = self.0.query_row(
            if closed_export_key.is_some(){
              "SELECT structure,source_id,title,body,revision FROM main.notes n JOIN available_books b ON b.id=n.book WHERE n.id=? AND b.closed=1"
            } else {"SELECT structure,source_id,title,body,revision FROM notes WHERE id=?"},
            [id],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?)),
        )?;
        if current != revision {
            return Err(Error::Conflict);
        }
        let initialize = initialize_plain && structure.is_none();
        let mut root = if let Some(raw) = structure {
            serde_json::from_str::<Value>(raw.trim_start_matches('\u{feff}'))
                .map_err(|_| invalid())?
        } else {
            let now = stamp(&self.0)?;
            let doc_id = match source_id {
                Some(v) => v,
                None => match closed_export_key {
                    Some(key) => key.to_string(),
                    None => new_id(&self.0, &now)?,
                },
            };
            let mut blocks = Vec::new();
            for part in body.split("\n\n") {
                if blocks.len() >= 50000 {
                    return Err(Error::Invalid("段落过多，请拆分文档"));
                }
                blocks.push(paragraph(&self.0, &now, part)?);
            }
            json!({"ID":doc_id,"Spec":"2","Type":"NodeDocument","Properties":{"id":doc_id,"type":"doc","updated":now},"Children":blocks})
        };
        siyuan::write_title(&mut root, &title)?;
        if initialize && closed_export_key.is_none() {
            let raw = serde_json::to_string(&root).map_err(|_| invalid())?;
            siyuan::check_size(raw.len())?;
            let changed = self.0.execute(
                "UPDATE main.notes SET structure=? WHERE id=? AND revision=? AND structure IS NULL",
                params![raw, id, revision],
            )?;
            if changed == 0 {
                return Err(Error::Conflict);
            }
        }
        Ok(root)
    }
    pub fn edit(&self, id: i64, revision: i64, edits: Vec<Edit>) -> Result<i64> {
        self.edit_with(id, revision, edits, false, |_, _| Ok(()))
            .map(|(version, _, _)| version)
    }
    pub(crate) fn edit_with<T>(
        &self,
        id: i64,
        revision: i64,
        edits: Vec<Edit>,
        live: bool,
        verify: impl FnOnce(&Value, &str) -> Result<T>,
    ) -> Result<(i64, T, Vec<String>)> {
        if edits.is_empty() || edits.len() > 4096 {
            return Err(invalid());
        }
        // Cap all preallocated cells, even when a batch requests thousands
        // of small tables. Reject before document() materializes plain text.
        let mut remaining = 50_000usize;
        let mut source_budget = siyuan::MAX_DOCUMENT_BYTES;
        for edit in &edits {
            if let Edit::Slash {
                command:
                    crate::slash::Command::Code { source, .. } | crate::slash::Command::Math { source },
                ..
            }
            | Edit::SourceBlock {
                value:
                    crate::source_block::Source::Code { text: source, .. }
                    | crate::source_block::Source::Math { text: source },
                ..
            } = edit
            {
                source_budget = source_budget
                    .checked_sub(source.len())
                    .ok_or(Error::Invalid("本批代码和公式超过文档大小上限"))?;
            }
            if let Edit::Table {
                edit: crate::table_edit::TableEdit::Create { rows, columns, .. },
            } = edit
            {
                let amount = rows.saturating_add(1).saturating_mul(*columns);
                remaining = remaining
                    .checked_sub(amount)
                    .ok_or(Error::Invalid("每批最多新建 5 万个表格单元格"))?;
            }
        }
        if live
            || edits
                .iter()
                .any(|edit| matches!(edit, Edit::ToggleTask { .. } | Edit::Table { .. }))
        {
            let (current, trash, structured): (i64, bool, bool) = self.0.query_row(
                "SELECT revision,trash,structure IS NOT NULL FROM notes WHERE id=?",
                [id],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
            )?;
            if current != revision || trash {
                return Err(Error::Conflict);
            }
            if !structured {
                return Err(invalid());
            }
        }
        // Materializing native IDs, changing the tree and checking surviving
        // references must succeed or roll back as a single edit.
        let tx = self.0.unchecked_transaction()?;
        let mut joined = Vec::new();
        let mut inserted = Vec::new();
        let mut root = self.document(id, revision)?;
        // Table commands validate the physical grid and any changed source
        // against its projection. A bookmark only affects a top-level block.
        // Keep the full snapshot guard for generic edits and mixed batches.
        let table_only = edits
            .iter()
            .all(|e| matches!(e, Edit::Table { .. } | Edit::Bookmark { .. }));
        let protected = (!table_only && siyuan::has_rich_table(&root)).then(|| root.clone());
        let now = stamp(&self.0)?;
        touch(&mut root, &now)?;
        let mut table_cache = None;
        for edit in edits {
            if live {
                crate::live::check(&root, &edit)?;
            }
            if !matches!(edit, Edit::Table { .. }) {
                table_cache = None;
            }
            let blocks = root["Children"].as_array_mut().ok_or_else(invalid)?;
            match edit {
                Edit::SourceBlock { path, block, value } if live => {
                    value.apply(&mut root, &path, block.as_deref(), &inserted, &now)?
                }
                Edit::SourceBlock { .. } => return Err(invalid()),
                Edit::Slash { path, command } if live => {
                    if let Some(key) = command.apply(&tx, &mut root, &path, &now)? {
                        inserted.push(key);
                    }
                }
                Edit::Slash { .. } => return Err(invalid()),
                Edit::InlineObject { patch } if live => patch.apply(&tx, id, &mut root, &now)?,
                Edit::InlineObject { .. } => return Err(invalid()),
                Edit::Outline { path, change } if live => {
                    crate::outline_edit::apply(&tx, &mut root, &path, change, &now, &mut joined)?
                }
                Edit::Outline { .. } => return Err(invalid()),
                Edit::PasteRich { insertion } if live => insertion.apply(&tx, &mut root, &now)?,
                Edit::PasteRich { .. } => return Err(invalid()),
                Edit::InsertInline {
                    parent,
                    index,
                    text,
                } => crate::live::insert(&mut root, &parent, index, text, &now)?,
                Edit::Math { edit } => crate::math_edit::apply(&self.0, &mut root, edit, &now)?,
                Edit::FormatBlocks {
                    first,
                    start,
                    last,
                    end,
                    style,
                } => {
                    crate::format::blocks(&mut root, (&first, start), (&last, end), &style, &now)?;
                }
                Edit::SplitBlock { path, offset } => {
                    crate::paragraph::split(&tx, &mut root, &path, offset, false, &now)?;
                }
                Edit::SplitNested { path, offset } => {
                    crate::paragraph::split(&tx, &mut root, &path, offset, true, &now)?;
                }
                Edit::JoinPrevious { index } => {
                    joined.push(crate::paragraph::join(&mut root, &[index], &now)?);
                }
                Edit::JoinNested { path } => {
                    if path.len() < 2 {
                        return Err(invalid());
                    }
                    joined.push(crate::paragraph::join(&mut root, &path, &now)?);
                }
                Edit::FormatRange {
                    parent,
                    first,
                    start,
                    last,
                    end,
                    style,
                } => crate::format::range(
                    &mut root,
                    &parent,
                    (first, start),
                    (last, end),
                    &style,
                    &now,
                )?,
                Edit::Table { edit } => crate::table_edit::apply_cached(
                    &self.0,
                    &mut root,
                    edit,
                    &now,
                    &mut table_cache,
                )?,
                Edit::ToggleTask { block, checked } => {
                    if block.trim().is_empty() || !toggle_task(&mut root, &block, checked, &now)? {
                        return Err(invalid());
                    }
                }
                Edit::Format {
                    path,
                    start,
                    end,
                    style,
                } => crate::format::format(&mut root, &path, start, end, &style, &now)?,
                Edit::Bookmark { index, label } => {
                    if label.len() > 1024 || label.contains('\0') {
                        return Err(invalid());
                    }
                    let node = if let Some(i) = index {
                        blocks.get_mut(i).ok_or_else(invalid)?
                    } else {
                        &mut root
                    };
                    if !node["ID"].is_string() {
                        return Err(invalid());
                    }
                    touch(node, &now)?;
                    if label.trim().is_empty() {
                        node["Properties"]
                            .as_object_mut()
                            .ok_or_else(invalid)?
                            .remove("bookmark");
                    } else {
                        node["Properties"]["bookmark"] =
                            json!(crate::attributes::encode("bookmark", &label)?)
                    }
                }
                Edit::Tag { index, label } => {
                    let label = label.trim().trim_matches('#');
                    if label.is_empty() || label.contains(['#', '\0', '\n']) || label.len() > 1024 {
                        return Err(invalid());
                    }
                    let block = blocks.get_mut(index).ok_or_else(invalid)?;
                    if !matches!(
                        block["Type"].as_str(),
                        Some("NodeParagraph" | "NodeHeading")
                    ) {
                        return Err(invalid());
                    }
                    touch(block, &now)?;
                    if block["Children"].is_null() {
                        block["Children"] = json!([])
                    }
                    block["Children"].as_array_mut().ok_or_else(invalid)?.push(json!({"Type":"NodeTextMark","TextMarkType":"tag","TextMarkTextContent":siyuan::encode_mark(label)}));
                }
                Edit::Text { path, text } => edit_text(&mut root, &path, &text, &now)?,
                Edit::Insert {
                    index,
                    text,
                    level: n,
                } => {
                    if index > blocks.len() {
                        return Err(invalid());
                    }
                    let mut node = paragraph(&self.0, &now, &text)?;
                    level(&mut node, n)?;
                    blocks.insert(index, node);
                }
                Edit::Delete { index } => {
                    if index >= blocks.len() {
                        return Err(invalid());
                    }
                    blocks.remove(index);
                    if blocks.is_empty() {
                        blocks.push(paragraph(&self.0, &now, "")?)
                    }
                }
                Edit::Move { index, to } => {
                    if index >= blocks.len() || to >= blocks.len() {
                        return Err(invalid());
                    }
                    let block = blocks.remove(index);
                    blocks.insert(to, block);
                }
                Edit::Heading { index, level: n } => {
                    let block = blocks.get_mut(index).ok_or_else(invalid)?;
                    level(block, n)?;
                    touch(block, &now)?;
                }
                Edit::Reference {
                    index,
                    target,
                    label,
                } => {
                    let block = blocks.get_mut(index).ok_or_else(invalid)?;
                    if !matches!(
                        block["Type"].as_str(),
                        Some("NodeParagraph" | "NodeHeading")
                    ) || target.is_empty()
                    {
                        return Err(invalid());
                    }
                    touch(block, &now)?;
                    if block["Children"].is_null() {
                        block["Children"] = json!([])
                    }
                    block["Children"].as_array_mut().ok_or_else(invalid)?.push(json!({
         "Type":"NodeTextMark","TextMarkType":"block-ref","TextMarkBlockRefID":target,
         "TextMarkBlockRefSubtype":"s","TextMarkTextContent":siyuan::encode_mark(&label)
      }));
                }
            }
        }
        if let Some(before) = protected {
            crate::rich_table::check_edit(&before, &root)?;
        }
        let raw = serde_json::to_string(&root).map_err(|_| invalid())?;
        let (_, draft) = siyuan::parse(&raw)?;
        let verified = verify(&root, &draft.body)?;
        let next = self.write_revision(id, revision, draft, Some(raw))?;
        check_unlinked(&tx, id, &joined)?;
        tx.commit()?;
        Ok((next, verified, inserted))
    }
    pub(crate) fn write_revision(
        &self,
        id: i64,
        revision: i64,
        d: Draft,
        structure: Option<String>,
    ) -> Result<i64> {
        check(&d)?;
        if let Some(raw) = &structure {
            siyuan::check_size(raw.len())?;
        }
        let changed = self.0.execute(
            "UPDATE main.notes SET title=?,body=?,structure=?,revision=revision+1,updated=unixepoch()
    WHERE id=? AND revision=? AND trash=0",
            params![d.title, d.body, structure, id, revision],
        )?;
        if changed == 0 {
            return Err(Error::Conflict);
        }
        Ok(revision + 1)
    }
}

/// Collect before writing the note. A currently unreferenced block may be
/// referenced by another incoming document later in this same transaction.
pub(crate) fn removed_ids(db: &Connection, id: i64, raw: &str) -> Result<Vec<String>> {
    // Match the ID extraction in title_refs.sql, including BOM handling.
    let mut stmt = db.prepare_cached(
        "SELECT block FROM source_blocks WHERE note=?1
         EXCEPT
         SELECT value FROM json_tree(ltrim(?2,char(65279)))
          WHERE key='ID' AND type='text' AND value<>''",
    )?;
    Ok(stmt
        .query_map((id, raw), |r| r.get(0))?
        .collect::<rusqlite::Result<_>>()?)
}

/// Run after indexing the revision, so references added and removed by the
/// same edit (including those in rich titles) are checked in their final state.
pub(crate) fn check_unlinked(db: &Connection, id: i64, removed: &[String]) -> Result<()> {
    if removed.is_empty() {
        return Ok(());
    }
    let mut query = db.prepare_cached(
        "SELECT 1 FROM source_refs r
         CROSS JOIN main.notes n ON n.id=r.note AND n.trash=0
         CROSS JOIN main.books b ON b.id=n.book
         WHERE r.target=?1 AND b.workspace IS (
             SELECT origin.workspace FROM books origin JOIN notes doc ON doc.book=origin.id WHERE doc.id=?2)
         LIMIT 1")?;
    for block in removed {
        if query.exists((block, id))? {
            return Err(Error::Invalid("将被移除的块仍有引用，请先解除引用再操作"));
        }
    }
    Ok(())
}
