use super::*;
use crate::api::{
    Document, INVALID_ID, NOT_FOUND, av, load,
    order::{children, heading_range, id, is_block, locate},
    refs,
};
use crate::attributes::decode;

fn text(v: &Value) -> &str {
    v.as_str().unwrap_or_default()
}

pub(super) fn walk(
    node: &Value,
    parent: &str,
    visit: &mut impl FnMut(&Value, &str) -> Result<()>,
) -> Result<()> {
    let block = if is_block(node) && !id(node).is_empty() {
        id(node)
    } else {
        parent
    };
    visit(node, block)?;
    if node["Type"] == "NodeDocument"
        && let Some(title) = crate::rich_title::read(node)?
    {
        for child in &title.nodes {
            walk(child, block, visit)?
        }
    }
    for child in children(node) {
        walk(child, block, visit)?
    }
    Ok(())
}
fn path_of(raw: &str) -> &str {
    raw.split(['?', '#']).next().unwrap_or_default()
}
pub(super) fn normalized(raw: &str) -> Option<String> {
    let path = path_of(raw);
    (raw.len() <= 4096 && local(path) && !raw.chars().any(char::is_control))
        .then(|| assets::unescape(path))
}
fn displayable(s: &str) -> bool {
    s.len() <= 4096
        && !s.chars().any(char::is_control)
        && (s.starts_with("https://") || s.starts_with("http://") || normalized(s).is_some())
}
pub(super) fn image(node: &Value) -> Option<(&str, &str)> {
    if node["Type"] != "NodeImage" {
        return None;
    }
    let src = text(
        &children(node)
            .iter()
            .find(|child| child["Type"] == "NodeLinkDest")?["Data"],
    );
    let props = &node["Properties"];
    let video = text(&props["custom-sy-live-photo-video"]);
    displayable(src).then_some((
        src,
        if props["custom-sy-live-photo"] == "1" && displayable(video) {
            video
        } else {
            ""
        },
    ))
}
fn info(doc: &Document, key: &str) -> Result<Value> {
    let mut path = vec![];
    if !locate(std::slice::from_ref(&doc.root), key, &mut path) {
        return Err(NOT_FOUND);
    }
    let node = *path.last().ok_or(NOT_FOUND)?;
    let mut database = false;
    for part in std::iter::once(node.node()).chain(heading_range(node)) {
        walk(part, "", &mut |n, _| {
            database |= n["Type"] == "NodeAttributeView";
            Ok(())
        })?
    }
    let props = &doc.root["Properties"];
    let custom = text(&props["custom-sy-template-export-name"]).trim();
    let dir = text(&props["custom-sy-template-export-directory"]).trim();
    if !dir.is_empty() && !relative(dir) {
        return Err(PATH);
    }
    let mut name = if custom.is_empty() {
        text(&refs::node_text(doc, key)?).to_owned()
    } else {
        custom.to_owned()
    };
    if name.is_empty() {
        name = key.to_owned()
    }
    Ok(json!({"name":name,"directory":dir,"hasDatabase":database}))
}

#[derive(Default)]
struct Link {
    kind: &'static str,
    raw: String,
    block: String,
    av: String,
    value: String,
}
impl Link {
    fn target(&self) -> &str {
        if self.kind == "annotation" {
            self.raw.rsplit_once('/').map_or("", |(path, _)| path)
        } else {
            &self.raw
        }
    }
}
fn title_image(doc: &Document) -> Option<String> {
    let css = decode(text(&doc.root["Properties"]["title-img"]));
    let dest = css
        .split_once("url(")?
        .1
        .split_once(')')?
        .0
        .trim()
        .trim_matches(['\'', '"']);
    normalized(dest).map(|_| dest.to_owned())
}
fn links(db: &Connection, doc: &Document) -> Result<Vec<Link>> {
    let mut out = vec![];
    let mut seen = BTreeSet::new();
    let mut remaining = 8usize << 20;
    if let Some(raw) = title_image(doc) {
        out.push(Link {
            kind: "title-image",
            raw,
            block: id(&doc.root).to_owned(),
            ..Link::default()
        })
    }
    walk(&doc.root, "", &mut |n, block| {
        let mut add = |kind, raw: &str, block: &str, av: &str, value: &str| -> Result<()> {
            if normalized(raw).is_none() {
                return Ok(());
            }
            remaining = remaining
                .checked_sub(raw.len() + block.len() + av.len() + value.len() + 256)
                .ok_or(LIMIT)?;
            out.push(Link {
                kind,
                raw: raw.to_owned(),
                block: block.to_owned(),
                av: av.to_owned(),
                value: value.to_owned(),
            });
            Ok(())
        };
        if let Some((_, video)) = image(n) {
            add("attribute", video, block, "", "")?
        }
        if let Some(props) = n["Properties"].as_object() {
            for (key, value) in props {
                if key.starts_with("custom-data-assets") || key == "data-assets" {
                    let dest = decode(text(value));
                    if dest.contains(",assets/") || dest.contains(" assets/") {
                        for raw in dest.split([',', ' ']) {
                            add("attribute", raw, block, "", "")?
                        }
                    } else {
                        add("attribute", &dest, block, "", "")?
                    }
                }
            }
        }
        match text(&n["Type"]) {
            "NodeLinkDest" => add("link", text(&n["Data"]).trim(), block, "", "")?,
            "NodeFileAnnotationRefID" => add("annotation", text(&n["Data"]), block, "", "")?,
            "NodeTextMark" => {
                for kind in text(&n["TextMarkType"]).split_whitespace() {
                    match kind {
                        "a" => add("link", text(&n["TextMarkAHref"]), block, "", "")?,
                        "file-annotation-ref" => add(
                            "annotation",
                            text(&n["TextMarkFileAnnotationRefID"]),
                            block,
                            "",
                            "",
                        )?,
                        _ => {}
                    }
                }
            }
            "NodeHTMLBlock" | "NodeInlineHTML" | "NodeIFrame" | "NodeAudio" | "NodeVideo"
            | "NodeWidget" => {
                for (kind, raw) in media::destinations(text(&n["Data"]))? {
                    add(kind, &raw, block, "", "")?
                }
            }
            "NodeAttributeView" => {
                let av_id = text(&n["AttributeViewID"]);
                if seen.insert(av_id.to_owned()) {
                    if seen.len() > 32 {
                        return Err(LIMIT);
                    }
                    let view =
                        av::query(db, "getAttributeView", &json!({"id":av_id,"blockID":block}))?;
                    for field in view["av"]["keyValues"].as_array().into_iter().flatten() {
                        for value in field["values"].as_array().into_iter().flatten() {
                            let row = text(&value["blockID"]);
                            let key = text(&value["id"]);
                            add("av-url", text(&value["url"]["content"]), row, av_id, key)?;
                            for asset in value["mAsset"].as_array().into_iter().flatten() {
                                add("av-asset", text(&asset["content"]), row, av_id, key)?
                            }
                        }
                    }
                }
            }
            _ => {}
        }
        Ok(())
    })?;
    Ok(out)
}
pub(super) fn document(db: &Connection, op: &str, v: &Value) -> Result<Value> {
    let key = required_string(v, "id")?;
    let preview = op == "getDocPreviewImages";
    let template = op == "getDocSaveAsTemplateInfo";
    if !valid(key) {
        if preview {
            return Err(Error::Invalid("document unavailable"));
        }
        if template {
            return Err(INVALID_ID);
        }
    }
    let doc = load(db, key)?.ok_or(if preview || template {
        NOT_FOUND
    } else {
        Error::Invalid("tree not found")
    })?;
    if template {
        return info(&doc, key);
    }
    let mut out = vec![];
    if op == "getDocAssets" {
        let retain = v["retainQueryStr"].is_null() || optional_bool(v, "retainQueryStr")?;
        let all = links(db, &doc)?;
        let mut seen = BTreeSet::new();
        for link in all
            .iter()
            .filter(|l| l.kind != "title-image")
            .chain(all.iter().filter(|l| l.kind == "title-image"))
        {
            let dest = link.target();
            if !dest.is_empty() && (link.kind == "title-image" || seen.insert(dest)) {
                out.push(json!(if retain {
                    dest
                } else {
                    dest.split('?').next().unwrap_or_default()
                }))
            }
        }
    } else {
        let mut budget = 8usize << 20;
        walk(&doc.root, "", &mut |node, _| {
            if let Some((src, video)) = image(node) {
                budget = budget
                    .checked_sub(src.len() + video.len() + doc.book.len() + 128)
                    .ok_or(LIMIT)?;
                let mut obj = json!(src);
                if preview {
                    obj = json!({"src":src,"notebook":doc.book});
                    if !video.is_empty() {
                        obj["video"] = json!(video)
                    }
                }
                out.push(obj);
            }
            Ok(())
        })?;
    }
    Ok(if out.is_empty() && !preview {
        Value::Null
    } else {
        Value::Array(out)
    })
}

// Visit active trees only. Never build a persistent mirror of the source or
// inspect history/trash for missing-link and reference search results.
pub(super) fn visit_documents(
    db: &Connection,
    ws: i64,
    mut visit: impl FnMut(&Document, i64, &str) -> Result<()>,
) -> Result<()> {
    // Keep tree bodies out of the ORDER BY sorter, even on a large library.
    let mut q = db.prepare(
        "SELECT n.id,b.source_path,n.source_path FROM notes n JOIN books b ON b.id=n.book
         WHERE b.workspace=? AND n.trash=0 AND n.structure IS NOT NULL
         AND (instr(n.structure,'assets') OR instr(n.structure,'NodeAttributeView')
              OR instr(n.structure,'\\u'))
         ORDER BY b.source_path,n.source_path,n.id",
    )?;
    let mut tree = db.prepare("SELECT structure,title,parent FROM notes WHERE id=? AND trash=0")?;
    let mut rows = q.query([ws])?;
    let mut budget = 128usize << 20;
    while let Some(entry) = rows.next()? {
        let note: i64 = entry.get(0)?;
        let mut data = tree.query([note])?;
        let r = data.next()?.ok_or(SCOPE)?;
        let raw = r.get_ref(0)?.as_str().map_err(|_| SCOPE)?;
        if raw.len() > 16 << 20 {
            return Err(LIMIT);
        }
        budget = budget.checked_sub(raw.len()).ok_or(LIMIT)?;
        let doc = Document {
            root: serde_json::from_str(raw.trim_start_matches('\u{feff}')).map_err(|_| SCOPE)?,
            book: entry.get(1)?,
            title: r.get(1)?,
            parent: r.get(2)?,
            book_name: String::new(),
        };
        let source: Option<String> = entry.get(2)?;
        visit(&doc, note, source.as_deref().unwrap_or_default())?;
    }
    Ok(())
}

pub(super) fn missing(db: &Connection, ws: i64) -> Result<Value> {
    let mut hits = BTreeMap::<String, BTreeSet<String>>::new();
    let mut budget = 4usize << 20;
    let mut check = db.prepare(
        "SELECT 1 FROM current_resources WHERE workspace=?1 AND path IN (?2,?3,?4)
                    UNION ALL SELECT 1 FROM attachments WHERE note=?5 AND path=?2",
    )?;
    visit_documents(db, ws, |doc, note, path| {
        for link in links(db, doc)? {
            let Some(p) = normalized(link.target()) else {
                continue;
            };
            let directory = path.trim_end_matches(".sy");
            if !check.exists((
                ws,
                &p,
                format!("{}/{p}", doc.book),
                format!("{directory}/{p}"),
                note,
            ))? {
                budget = budget
                    .checked_sub(p.len() + link.block.len() + 128)
                    .ok_or(LIMIT)?;
                hits.entry(p).or_default().insert(link.block);
            }
        }
        Ok(())
    })?;
    Ok(Value::Array(
        hits.into_iter()
            .map(|(p, blocks)| json!({"item":p,"name":base(&p),"blockIDs":blocks}))
            .collect(),
    ))
}

fn request(raw: &str) -> Result<String> {
    if raw.contains(['?', '#']) {
        return Err(Error::Invalid(
            "request paths must not contain query parameters or fragments; encrypted assets are not supported",
        ));
    }
    if raw.len() > 4096 {
        return Err(LIMIT);
    }
    normalized(raw).ok_or_else(|| Error::Api {
        code: -1,
        msg: format!("invalid asset path: {raw:?}"),
        data: Value::Null,
    })
}
pub(super) fn references(db: &Connection, ws: i64, v: &Value) -> Result<Value> {
    let batch = !v["paths"].is_null();
    let paths = if batch {
        if !v["path"].is_null() {
            return Err(Error::Invalid("path and paths are mutually exclusive"));
        }
        string_array(v, "paths", true)?
            .into_iter()
            .map(request)
            .collect::<Result<Vec<_>>>()?
    } else {
        vec![request(
            v["path"]
                .as_str()
                .ok_or(Error::Invalid("[path] is required"))?,
        )?]
    };
    let mut result =
        json!({"references":[],"skippedNotebooks":[],"dryRun":true,"historyPath":"","updated":0});
    if paths.is_empty() {
        return Err(Error::Api {
            code: -1,
            msg: "at least one asset path or mapping is required".into(),
            data: result,
        });
    }
    let mut wanted = BTreeMap::<&str, Vec<Value>>::new();
    for p in &paths {
        if wanted.insert(p, vec![]).is_some() {
            let msg = format!("duplicate oldPath: {p}");
            result["items"]=Value::Array(paths.iter().map(|path|json!({"oldPath":path,"newPath":"","ok":false,"reason":msg,"references":[],"updated":0})).collect());
            return Err(Error::Api {
                code: -1,
                msg,
                data: result,
            });
        }
    }
    let mut refs = vec![];
    let mut budget = 4usize << 20;
    let mut add = |p: &str, link: &Link, book: &str, root: &str, path: &str| -> Result<()> {
        if let Some(hits) = wanted.get_mut(p) {
            budget = budget
                .checked_sub(
                    p.len()
                        + link.raw.len()
                        + link.av.len()
                        + link.value.len()
                        + link.block.len()
                        + root.len()
                        + book.len()
                        + path.len()
                        + 512,
                )
                .ok_or(LIMIT)?;
            let hit = json!({
                "oldPath":p,"type":link.kind,"notebook":book,"rootID":root,"path":path,
                "blockID":link.block,"avID":link.av,"valueID":link.value,
                "reference":link.raw,"replacement":"","relinkable":true,"reason":""
            });
            if batch {
                hits.push(hit.clone())
            }
            refs.push(hit)
        }
        Ok(())
    };
    let mut av_seen = BTreeSet::new();
    visit_documents(db, ws, |doc, _, _| {
        let path = doc.path(db, false)?;
        let mut av_ids = BTreeSet::new();
        for link in links(db, doc)? {
            let Some(p) = normalized(link.target()) else {
                continue;
            };
            if link.av.is_empty() {
                add(&p, &link, &doc.book, id(&doc.root), &path)?
            } else if !av_seen.contains(&link.av) {
                av_ids.insert(link.av.clone());
                add(&p, &link, "", "", &format!("storage/av/{}.json", link.av))?
            }
        }
        av_seen.extend(av_ids);
        Ok(())
    })?;
    for p in &paths {
        if p.to_ascii_lowercase().ends_with(".pdf")
            && db
                .prepare_cached("SELECT 1 FROM current_resources WHERE workspace=? AND path=?")?
                .exists((ws, p))?
            && annotation_data(db, ws, p)?.is_some()
        {
            add(
                p,
                &Link {
                    kind: "annotation-file",
                    raw: p.clone(),
                    ..Link::default()
                },
                "",
                "",
                &format!("{p}.sya"),
            )?
        }
    }
    for p in &paths {
        if ocr(db, ws, p)?.is_some() {
            add(
                p,
                &Link {
                    kind: "ocr",
                    raw: p.clone(),
                    ..Link::default()
                },
                "",
                "",
                "assets/ocr-texts.json",
            )?
        }
    }
    result["references"] = Value::Array(refs);
    if batch {
        result["items"]=Value::Array(paths.iter().map(|p|json!({"oldPath":p,"newPath":"","ok":true,"reason":"","references":wanted.remove(p.as_str()),"updated":0})).collect())
    }
    Ok(result)
}
