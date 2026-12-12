//! Offline editing and explicit conversion of **one** SiYuan notebook (not DejaVu).
//! Operate on a static copy, never a live workspace. The editor creates its
//! own in-memory Store. No regular profile is opened. The native AEAD
//! authenticates individual objects, not the directory:
//! deletion, rollback and moving a document under a different parent cannot
//! generally be detected. Book names, paths and auxiliary sort data are public.

mod assets;
mod index;
mod keys;
pub(crate) mod paths;
mod session;
pub use session::Session;

use crate::{Error, Result, api::valid, notebook, siyuan, unique_json};
use keys::{BoxCrypt, Keys};
use rusqlite::Connection;
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use serde_json::{Value, json};
use std::sync::atomic::{AtomicBool, Ordering};
use std::{collections::HashSet, fs::File, path::Path};
use zeroize::Zeroizing;

static NEVER: AtomicBool = AtomicBool::new(false);
fn check_cancel(cancel: &AtomicBool) -> Result<()> {
    if cancel.load(Ordering::Relaxed) {
        return Err(Error::Invalid("已取消本次操作"));
    }
    Ok(())
}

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

fn config(dir: &File) -> Result<(Value, Value)> {
    let raw = paths::read(paths::open(dir, CONF)?, SMALL)?;
    let conf: Value = parse(&raw)?;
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
    let clean: Value = parse(&notebook::new_config(name, 0))?;
    Ok((conf, clean))
}

fn load(dir: &File, id: &str, password: &str, backup: &[u8]) -> Result<(Keys, Value)> {
    let (mut conf, mut clean) = config(dir)?;
    if conf["encrypted"] != true {
        return Err(INVALID);
    }
    let crypt: BoxCrypt = serde_json::from_value(conf["boxCrypt"].take()).map_err(|_| INVALID)?;
    let second: BoxCrypt = parse(&paths::read(paths::open(dir, BOX_KEY)?, SMALL)?)?;
    if crypt != second {
        return Err(AUTH);
    }
    let (keys, metadata) = Keys::load(id, password, backup, crypt)?;
    parse::<Metadata>(&metadata)?.apply(&mut clean)?;
    Ok((keys, clean))
}

fn seal_config(stage: &Path, id: &str, password: &str, mut conf: Value) -> Result<Keys> {
    let name = conf["name"].as_str().ok_or(INVALID)?;
    let mut clean: Value = parse(&notebook::new_config(name, 0))?;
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
    paths::write(stage, &format!("{id}/{CONF}"), &encode(&clean)?)?;
    Ok(keys)
}

#[derive(Clone, Copy)]
enum Mode<'a> {
    Encrypt(&'a Path),
    Decrypt(&'a Path),
    Unlock(&'a Connection),
    Save(&'a Connection, &'a Path, &'a Keys),
}

struct Transfer<'a> {
    id: &'a str,
    mode: Mode<'a>,
    cancel: &'a AtomicBool,
    keys: Keys,
    report: Report,
    documents: HashSet<String>,
}

impl<'a> Transfer<'a> {
    fn new(id: &'a str, mode: Mode<'a>, keys: Keys) -> Self {
        Self {
            id,
            mode,
            cancel: &NEVER,
            keys,
            documents: HashSet::new(),
            report: Report {
                notebook: id.to_owned(),
                encrypted: !matches!(mode, Mode::Decrypt(_)),
                documents: 0,
                assets: 0,
                av_files: 0,
                authenticated_inventory: false,
                reset_legacy_settings: true,
                visible_paths: true,
            },
        }
    }

    fn cancellable(mut self, cancel: &'a AtomicBool) -> Self {
        self.cancel = cancel;
        self
    }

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
        let encrypt = matches!(self.mode, Mode::Encrypt(_));
        let input = paths::read(file, (64 << 20) + 35)?;
        let mut plain = if encrypt {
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
            let raw = std::str::from_utf8(&plain).map_err(|_| INVALID)?;
            let (doc, draft) = siyuan::parse(raw)?;
            if path.rsplit('/').next() != Some(&format!("{doc}.sy"))
                || !self.documents.insert(doc.clone())
            {
                return Err(INVALID);
            }
            self.report.documents += 1;
            match self.mode {
                Mode::Unlock(db) => session::insert(db, path, &doc, raw, draft)?,
                Mode::Save(db, _, _) => plain = session::current(db, path, &doc)?,
                _ => (),
            }
        }
        let out = format!("{id}/{path}");
        match self.mode {
            Mode::Unlock(_) => Ok(()),
            Mode::Decrypt(stage) => {
                paths::write(stage, if av.is_some() { path } else { &out }, &plain)
            }
            Mode::Encrypt(stage) => paths::write(stage, &out, &keys::seal(key, &aad, &plain)?),
            Mode::Save(_, stage, fresh) => {
                let next = if av.is_some() { &fresh.av } else { &fresh.file };
                paths::write(stage, &out, &keys::seal(next, &aad, &plain)?)
            }
        }
    }

    fn process(&mut self, dir: &File, path: &str) -> Result<()> {
        let id = self.id;
        let encrypt = matches!(self.mode, Mode::Encrypt(_));
        if path == CONF || path == BOX_KEY && !encrypt {
            return Ok(());
        }
        let input = paths::open(dir, path)?;
        let out = format!("{id}/{path}");
        if let Some(name) = path.strip_prefix("assets/").filter(|n| !n.contains('/')) {
            let output = match self.mode {
                Mode::Unlock(_) => assets::Output::Verify,
                Mode::Decrypt(stage) => assets::Output::Plain(paths::create(stage, &out)?),
                Mode::Encrypt(stage) => {
                    assets::Output::Sealed(&self.keys.asset, paths::create(stage, &out)?)
                }
                Mode::Save(_, stage, fresh) => {
                    assets::Output::Sealed(&fresh.asset, paths::create(stage, &out)?)
                }
            };
            assets::transfer(
                (!encrypt).then_some(&self.keys.asset),
                id,
                name,
                input,
                output,
                self.cancel,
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
            match self.mode {
                Mode::Unlock(_) => (),
                Mode::Encrypt(stage) | Mode::Decrypt(stage) | Mode::Save(_, stage, _) => {
                    paths::write(stage, &out, &bytes)?
                }
            }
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
    fn run(mut self, root: &File, dir: &File, entries: &paths::Entries) -> Result<Report> {
        let id = self.id;
        let encrypted = matches!(self.mode, Mode::Encrypt(_));
        let prefix = format!("{id}/");
        for entry in entries.keys() {
            check_cancel(self.cancel)?;
            if encrypted && entry.starts_with("storage/av/") {
                self.process(root, entry)?;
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
            self.process(dir, relative)?;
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
        if self.documents.is_empty() || paths::list(if encrypted { root } else { dir })? != *entries
        {
            return Err(INVALID);
        }
        Ok(self.report)
    }
}

fn transfer(
    root: &File,
    id: &str,
    stage: &Path,
    password: &str,
    backup: Option<File>,
) -> Result<Report> {
    let dir = paths::child(root, id, true)?;
    let entries = paths::list(if backup.is_none() { root } else { &dir })?;
    let tx = if let Some(file) = backup {
        let (keys, clean) = load(&dir, id, password, &paths::read(file, SMALL)?)?;
        paths::write(stage, &format!("{id}/{CONF}"), &encode(&clean)?)?;
        Transfer::new(id, Mode::Decrypt(stage), keys)
    } else {
        let (conf, _) = config(&dir)?;
        Transfer::new(
            id,
            Mode::Encrypt(stage),
            seal_config(stage, id, password, conf)?,
        )
    };
    tx.run(root, &dir, &entries)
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
    check_password(password)?;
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

fn check_password(password: &str) -> Result<()> {
    if password.is_empty() || password.trim() != password || password.contains(['\n', '\r', '\0']) {
        return Err(Error::Invalid("主密码不能为空或包含换行、空字符及首尾空白"));
    }
    Ok(())
}
