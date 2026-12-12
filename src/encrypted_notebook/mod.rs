//! Explicit, offline conversion of **one** SiYuan notebook (not DejaVu).
//! Operate on a static copy, never a live workspace. No Store or profile is
//! opened. The native AEAD authenticates individual objects, not the directory:
//! deletion, rollback and moving a document under a different parent cannot
//! generally be detected. Book names, paths and auxiliary sort data are public.

mod assets;
mod index;
mod keys;
pub(crate) mod paths;

use crate::{Error, Result, api::valid, notebook, siyuan, unique_json};
use keys::{BoxCrypt, Keys};
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use serde_json::{Value, json};
use std::{collections::HashSet, fs::File, path::Path};
use zeroize::Zeroizing;

const AUTH: Error = Error::Invalid("笔记本主密码错误、密钥备份不匹配或密文认证失败");
const INVALID: Error = Error::Invalid("加密笔记本格式不支持、内容损坏或缺少必要文件");
const CONF: &str = ".siyuan/conf.json";
const BOX_KEY: &str = ".siyuan/notebook-crypto-backup.json";
const BACKUP: &str = ".siyuan/data-crypto-backup.json";
const SMALL: u64 = 4 << 20;

#[derive(Debug, Serialize)]
pub struct Report {
    pub notebook: String,
    pub encrypted: bool,
    pub documents: usize,
    pub assets: usize,
    pub av_files: usize,
    /// No authenticated inventory exists in SiYuan's live data format.
    pub authenticated_inventory: bool,
    /// The copy uses safe defaults for unverified templates and custom settings.
    pub reset_legacy_settings: bool,
    /// Native names, including on-disk attachment names, are public.
    pub visible_paths: bool,
}

fn parse<T: DeserializeOwned>(bytes: &[u8]) -> Result<T> {
    let raw = std::str::from_utf8(bytes)
        .map_err(|_| INVALID)?
        .trim_start_matches('\u{feff}');
    unique_json::check(raw).map_err(|_| INVALID)?;
    serde_json::from_str(raw).map_err(|_| INVALID)
}

fn encode<T: Serialize>(object: &T) -> Result<Zeroizing<Vec<u8>>> {
    serde_json::to_vec(object)
        .map(Zeroizing::new)
        .map_err(|_| INVALID)
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
struct Metadata {
    #[serde(default)]
    version: u8,
    #[serde(skip_serializing_if = "Option::is_none")]
    document_targets: Option<Value>,
    icon: String,
    sort: i64,
    sort_mode: i64,
}

const TARGETS: [&str; 3] = ["docCreateTarget", "refCreateTarget", "dailyNoteTarget"];

impl Metadata {
    fn from_conf(conf: &Value) -> Result<Self> {
        let mut targets = json!({});
        for name in TARGETS {
            if !conf[name].is_null() {
                if !conf[name].is_object() {
                    return Err(INVALID);
                }
                targets[name] = conf[name].clone();
            }
        }
        let has_targets = targets != json!({});
        Ok(Self {
            version: if has_targets { 2 } else { 1 },
            document_targets: has_targets.then_some(targets),
            icon: conf["icon"].as_str().ok_or(INVALID)?.into(),
            sort: conf["sort"].as_i64().ok_or(INVALID)?,
            sort_mode: conf["sortMode"].as_i64().ok_or(INVALID)?,
        })
    }
    fn apply(self, conf: &mut Value) -> Result<()> {
        if self.version > 2 || self.version < 2 && self.document_targets.is_some() {
            return Err(INVALID);
        }
        if let Some(targets) = self.document_targets {
            for (k, v) in targets.as_object().ok_or(INVALID)? {
                if !TARGETS.contains(&k.as_str()) || !v.is_object() {
                    return Err(INVALID);
                }
                conf[k] = v.clone();
            }
        }
        conf["icon"] = json!(self.icon);
        conf["sort"] = json!(self.sort);
        conf["sortMode"] = json!(self.sort_mode);
        Ok(())
    }
}

fn configure(
    dir: &File,
    stage: &Path,
    id: &str,
    password: &str,
    backup: Option<File>,
) -> Result<Keys> {
    let raw = paths::read(paths::open(dir, CONF)?, SMALL)?;
    let mut conf: Value = parse(&raw)?;
    for key in conf.as_object().ok_or(INVALID)?.keys() {
        if ["name", "encrypted", "boxCrypt", "sort", "icon", "sortMode"]
            .into_iter()
            .chain(TARGETS)
            .any(|s| key != s && key.eq_ignore_ascii_case(s))
        {
            return Err(INVALID);
        }
    }
    let name = conf["name"]
        .as_str()
        .filter(|s| !s.is_empty() && s.len() <= 4096 && !s.contains('\0'))
        .ok_or(INVALID)?;
    // Do not propagate unauthenticated automation paths or template settings.
    // SiYuan stores the notebook name outside the encrypted metadata.
    let mut clean: Value = parse(&notebook::new_config(name, 0))?;
    let keys = if let Some(backup) = backup {
        if conf["encrypted"] != true {
            return Err(INVALID);
        }
        let crypt: BoxCrypt =
            serde_json::from_value(conf["boxCrypt"].take()).map_err(|_| INVALID)?;
        let second: BoxCrypt = parse(&paths::read(paths::open(dir, BOX_KEY)?, SMALL)?)?;
        if crypt != second {
            return Err(AUTH);
        }
        let (keys, metadata) = Keys::load(id, password, &paths::read(backup, SMALL)?, crypt)?;
        parse::<Metadata>(&metadata)?.apply(&mut clean)?;
        keys
    } else {
        // Box.GetConf deserializes an older notebook on top of NewBoxConf.
        // Default only absent keys. Explicitly invalid or ambiguous metadata
        // must never be treated as an unencrypted notebook.
        for field in ["encrypted", "sort", "icon", "sortMode"] {
            if conf.get(field).is_none() {
                conf[field] = clean[field].clone();
            }
        }
        if conf["encrypted"] != false || !conf["boxCrypt"].is_null() {
            return Err(INVALID);
        }
        let metadata = Metadata::from_conf(&conf)?;
        let (keys, backup, crypt) = Keys::create(id, password, &encode(&metadata)?)?;
        paths::write(stage, BACKUP, &encode(&backup)?)?;
        paths::write(stage, &format!("{id}/{BOX_KEY}"), &encode(&crypt)?)?;
        clean["encrypted"] = json!(true);
        clean["boxCrypt"] = json!(crypt);
        keys
    };
    paths::write(stage, &format!("{id}/{CONF}"), &encode(&clean)?)?;
    Ok(keys)
}

struct Transfer<'a> {
    id: &'a str,
    stage: &'a Path,
    keys: Keys,
    report: Report,
    documents: HashSet<String>,
}

impl Transfer<'_> {
    fn object(&mut self, file: File, path: &str, av: Option<&str>) -> Result<()> {
        let id = self.id;
        let (key, aad) = match av {
            Some(name @ ("mirror" | "relation")) => {
                (&self.keys.av, format!("siyuan:av-{name}:{id}"))
            }
            Some(name) => (&self.keys.av, format!("siyuan:av:{id}:{name}")),
            None => (
                &self.keys.file,
                format!(
                    "siyuan:file:{id}:{}",
                    path.rsplit('/').next().ok_or(INVALID)?
                ),
            ),
        };
        let encrypt = self.report.encrypted;
        let input = paths::read(file, (64 << 20) + 35)?;
        let plain = if encrypt {
            input
        } else {
            keys::open(key, &aad, &input)?
        };
        if let Some(name) = av {
            if path.ends_with(".msgpack") {
                index::check(&plain)?;
            } else {
                let data: Value = parse(&plain)?;
                if !data.is_object()
                    || (!matches!(name, "mirror" | "relation") && data["id"] != name)
                {
                    return Err(INVALID);
                }
            }
            self.report.av_files += 1;
        } else {
            let (doc, _) = siyuan::parse(std::str::from_utf8(&plain).map_err(|_| INVALID)?)?;
            if path.rsplit('/').next() != Some(&format!("{doc}.sy")) || !self.documents.insert(doc)
            {
                return Err(INVALID);
            }
            self.report.documents += 1;
        }
        let out = if av.is_some() && !encrypt {
            path.to_owned()
        } else {
            format!("{id}/{path}")
        };
        if encrypt {
            paths::write(self.stage, &out, &keys::seal(key, &aad, &plain)?)
        } else {
            paths::write(self.stage, &out, &plain)
        }
    }

    fn process(&mut self, dir: &File, path: &str) -> Result<()> {
        let id = self.id;
        let encrypt = self.report.encrypted;
        if path == CONF || path == BOX_KEY && !encrypt {
            return Ok(());
        }
        let input = paths::open(dir, path)?;
        let out = format!("{id}/{path}");
        if let Some(name) = path.strip_prefix("assets/").filter(|n| !n.contains('/')) {
            assets::transfer(
                &self.keys.asset,
                id,
                name,
                input,
                paths::create(self.stage, &out)?,
                encrypt,
            )?;
            self.report.assets += 1;
        } else if path == "storage/av/blocks.msgpack" {
            self.object(input, path, Some("mirror"))?;
        } else if path == "storage/av/relations.msgpack" {
            self.object(input, path, Some("relation"))?;
        } else if let Some(name) = path
            .strip_prefix("storage/av/")
            .and_then(|p| p.strip_suffix(".json"))
            .filter(|s| valid(s) || matches!(*s, "mirror" | "relation"))
        {
            self.object(input, path, Some(name))?;
        } else if matches!(path, ".siyuan/sort.json" | ".siyuan/boxDoc.json") {
            let bytes = paths::read(input, SMALL)?;
            let data: Value = parse(&bytes)?;
            if path.ends_with("/boxDoc.json") {
                if data != json!({"spec":1,"boxDocID":id}) {
                    return Err(INVALID);
                }
            } else if !data
                .as_object()
                .is_some_and(|m| m.iter().all(|(k, v)| valid(k) && v.is_i64()))
            {
                return Err(INVALID);
            }
            paths::write(self.stage, &out, &bytes)?;
        } else if path
            .strip_suffix(".sy")
            .is_some_and(|s| s.split('/').all(valid))
        {
            self.object(input, path, None)?;
        } else {
            return Err(Error::Invalid("笔记本含有暂不支持的文件，已停止转换"));
        }
        Ok(())
    }
}

fn transfer(
    root: &File,
    id: &str,
    stage: &Path,
    password: &str,
    backup: Option<File>,
) -> Result<Report> {
    let encrypted = backup.is_none();
    let dir = paths::child(root, id, true)?;
    let entries = if encrypted {
        paths::list(root)?
    } else {
        paths::list(&dir)?
    };
    let keys = configure(&dir, stage, id, password, backup)?;
    let mut tx = Transfer {
        id,
        stage,
        keys,
        documents: HashSet::new(),
        report: Report {
            notebook: id.into(),
            encrypted,
            documents: 0,
            assets: 0,
            av_files: 0,
            authenticated_inventory: false,
            reset_legacy_settings: true,
            visible_paths: true,
        },
    };
    let prefix = format!("{id}/");
    for entry in entries.keys() {
        if encrypted && entry.starts_with("storage/av/") {
            tx.process(root, entry)?;
            continue;
        }
        let relative = if encrypted {
            entry.strip_prefix(&prefix).ok_or(INVALID)?
        } else {
            entry
        };
        if encrypted && relative.starts_with("storage/") {
            return Err(INVALID);
        }
        tx.process(&dir, relative)?;
    }
    // The parent hierarchy is not authenticated, so require a complete,
    // internally consistent set of ancestor documents in the selected book.
    for path in entries.keys() {
        if path.ends_with(".sy") && !path.starts_with("assets/") && !path.contains("/assets/") {
            let mut current = Path::new(path);
            while let Some(parent) = current.parent().filter(|p| !p.as_os_str().is_empty()) {
                if encrypted && parent == Path::new(id) {
                    break;
                }
                let doc = format!("{}.sy", parent.to_str().ok_or(INVALID)?);
                if !entries.contains_key(&doc) {
                    return Err(INVALID);
                }
                current = parent;
            }
        }
    }
    if tx.documents.is_empty() || paths::list(if encrypted { root } else { &dir })? != entries {
        return Err(INVALID);
    }
    Ok(tx.report)
}

/// Decrypt an isolated notebook to a new data directory. If no backup file
/// is given, read the native backup in the selected book's data directory.
pub fn decrypt(
    box_dir: &Path,
    output: &Path,
    password: &str,
    backup: Option<&Path>,
) -> Result<Report> {
    let id = box_dir
        .file_name()
        .and_then(|s| s.to_str())
        .filter(|s| valid(s))
        .ok_or(INVALID)?;
    let data = paths::directory(box_dir.parent().ok_or(INVALID)?)?;
    let file = if let Some(file) = backup {
        paths::external(file)?
    } else {
        paths::open(&data, BACKUP)?
    };
    paths::publish(&data, output, |stage| {
        transfer(&data, id, stage, password, Some(file))
    })
}

/// Create a fresh native key hierarchy for a standalone, single-book data
/// directory. This neither adopts existing master keys nor modifies the input.
/// Names, including asset disk names, remain visible in SiYuan's format.
pub fn encrypt(data: &Path, output: &Path, password: &str) -> Result<Report> {
    if password.is_empty() || password.trim() != password || password.contains(['\n', '\r', '\0']) {
        return Err(Error::Invalid("主密码不能为空或包含换行、空字符及首尾空白"));
    }
    let data = paths::directory(data)?;
    let files = paths::list(&data)?;
    let id = files
        .keys()
        .filter_map(|path| path.split('/').next())
        .find(|s| valid(s))
        .ok_or(INVALID)?;
    let prefix = format!("{id}/");
    if files
        .keys()
        .any(|s| !s.starts_with(&prefix) && !s.starts_with("storage/av/"))
    {
        return Err(Error::Invalid("仅支持单个笔记本的独立数据目录"));
    }
    paths::publish(&data, output, |stage| {
        transfer(&data, id, stage, password, None)
    })
}
