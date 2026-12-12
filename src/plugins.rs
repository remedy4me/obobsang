//! Local package copies. Never resolve package-provided paths, load dependencies,
//! or evaluate scripts during installation or activation.
use crate::{Error, Result, Store};
use rusqlite::{Connection, OptionalExtension, params};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::{
    collections::BTreeMap,
    fs::File,
    io::{self, Read},
    path::{Component, Path},
    sync::LazyLock,
};

const MANIFEST_LIMIT: u64 = 256 * 1024;
const SCRIPT_LIMIT: u64 = 16 * 1024 * 1024;
const LOCALE_LIMIT: u64 = 1024 * 1024;

pub(crate) fn init(db: &Connection) -> Result<()> {
    db.execute_batch(
        "CREATE TABLE IF NOT EXISTS plugins(
            name TEXT PRIMARY KEY NOT NULL,
            manifest TEXT NOT NULL,
            js TEXT NOT NULL,
            i18n TEXT NOT NULL,
            enabled INTEGER NOT NULL DEFAULT 0 CHECK(enabled IN (0,1))
        );
        CREATE TRIGGER IF NOT EXISTS immutable_plugin_copy
        BEFORE UPDATE OF name, manifest, js, i18n ON plugins
        BEGIN SELECT RAISE(ABORT,'plugin copy is immutable'); END;",
    )?;
    Ok(())
}

#[derive(Debug, Serialize)]
pub struct PluginInfo {
    pub name: String,
    pub title: String,
    pub version: String,
    pub author: String,
    pub description: String,
    pub enabled: bool,
}

pub(crate) struct PluginCode {
    pub name: String,
    pub js: String,
    pub i18n: Value,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Manifest {
    name: String,
    version: String,
    #[serde(default)]
    author: String,
    #[serde(default)]
    display_name: BTreeMap<String, String>,
    #[serde(default)]
    description: BTreeMap<String, String>,
}

fn localized<'a>(labels: &'a BTreeMap<String, String>, fallback: &'a str) -> &'a str {
    ["zh-CN", "zh_CN", "default", "en", "en_US"]
        .iter()
        .filter_map(|key| labels.get(*key))
        .map(|s| s.trim())
        .find(|s| !s.is_empty())
        .unwrap_or(fallback)
}

// Match the portable package-name rules from kernel/bazaar/package.go.
fn valid_name(name: &str) -> bool {
    static PRINTABLE: LazyLock<regex::Regex> =
        LazyLock::new(|| regex::Regex::new(r"\A[\p{L}\p{M}\p{N}\p{P}\p{S} ]+\z").unwrap());
    if name.is_empty()
        || name.len() > 255
        || name.starts_with(['.', ' '])
        || name.ends_with(['.', ' '])
        || name.contains("..")
        || name.contains(['<', '>', '&', '\'', '"', ':', '/', '\\', '|', '?', '*'])
        || !PRINTABLE.is_match(name)
    {
        return false;
    }
    let upper = name.to_ascii_uppercase();
    !matches!(upper.as_str(), "CON" | "PRN" | "AUX" | "NUL")
        && !matches!(
            upper.as_bytes(),
            [b'C', b'O', b'M', b'1'..=b'9'] | [b'L', b'P', b'T', b'1'..=b'9']
        )
}

fn parse(raw: &str, enabled: bool) -> Result<PluginInfo> {
    let m: Manifest = serde_json::from_str(raw.trim_start_matches('\u{feff}'))
        .map_err(|_| Error::Invalid("插件清单格式无效"))?;
    if !valid_name(&m.name) {
        return Err(Error::Invalid("插件名称无效"));
    }
    if m.version.trim().is_empty()
        || m.version.len() > 256
        || m.version.chars().any(char::is_control)
    {
        return Err(Error::Invalid("插件版本无效"));
    }
    let title = localized(&m.display_name, &m.name).to_owned();
    let description = localized(&m.description, "").to_owned();
    Ok(PluginInfo {
        name: m.name,
        title,
        version: m.version,
        author: m.author,
        description,
        enabled,
    })
}

#[cfg(target_os = "linux")]
struct Directory(std::os::fd::OwnedFd);
#[cfg(target_os = "linux")]
impl Directory {
    // Pin the selected directory. Each step opens a single component, so that
    // replacing any ancestor with a symlink cannot redirect later file reads.
    fn open(path: &Path) -> io::Result<Self> {
        use rustix::fs::{Mode, OFlags, open, openat};
        let flags = OFlags::PATH | OFlags::DIRECTORY | OFlags::NOFOLLOW | OFlags::CLOEXEC;
        let mut dir = open("/", flags, Mode::empty())?;
        for part in path.components() {
            if let Component::Normal(name) = part {
                dir = openat(&dir, name, flags, Mode::empty())?;
            }
        }
        Ok(Self(dir))
    }
    fn file(&self, name: &str) -> io::Result<File> {
        use rustix::fs::{AtFlags, FileType, Mode, OFlags, openat, statat};
        let dir;
        let parent = if name == "zh_CN.json" {
            dir = openat(
                &self.0,
                "i18n",
                OFlags::PATH | OFlags::DIRECTORY | OFlags::NOFOLLOW | OFlags::CLOEXEC,
                Mode::empty(),
            )?;
            &dir
        } else {
            &self.0
        };
        let info = statat(parent, name, AtFlags::SYMLINK_NOFOLLOW)?;
        if FileType::from_raw_mode(info.st_mode) != FileType::RegularFile {
            return Err(io::Error::other("插件文件不能是链接或特殊文件"));
        }
        let flags =
            OFlags::RDONLY | OFlags::NOFOLLOW | OFlags::NONBLOCK | OFlags::NOCTTY | OFlags::CLOEXEC;
        Ok(openat(parent, name, flags, Mode::empty())?.into())
    }
}

#[cfg(not(target_os = "linux"))]
struct Directory(std::path::PathBuf);
#[cfg(not(target_os = "linux"))]
impl Directory {
    fn open(path: &Path) -> io::Result<Self> {
        #[cfg(windows)]
        if !matches!(path.components().next(),Some(Component::Prefix(p)) if matches!(p.kind(),std::path::Prefix::Disk(_) | std::path::Prefix::VerbatimDisk(_)))
        {
            return Err(io::Error::other("请选择本地插件目录"));
        }
        for dir in path.ancestors().collect::<Vec<_>>().into_iter().rev() {
            let meta = std::fs::symlink_metadata(dir)?;
            if !meta.is_dir() || meta.is_symlink() {
                return Err(io::Error::other("插件目录不能是链接"));
            }
        }
        Ok(Self(path.to_owned()))
    }
    fn file(&self, name: &str) -> io::Result<File> {
        let parent = if name == "zh_CN.json" {
            Self::open(&self.0.join("i18n"))?.0
        } else {
            self.0.clone()
        };
        let path = parent.join(name);
        if !std::fs::symlink_metadata(&path)?.is_file() {
            return Err(io::Error::other("插件文件不能是链接或特殊文件"));
        }
        File::open(path)
    }
}

fn read(file: File, limit: u64) -> Result<String> {
    let meta = file.metadata()?;
    if !meta.is_file() || meta.len() > limit {
        return Err(Error::Invalid("插件文件过大或类型无效"));
    }
    let mut raw = String::new();
    file.take(limit + 1).read_to_string(&mut raw)?;
    if raw.len() as u64 != meta.len() || raw.contains('\0') {
        return Err(Error::Invalid("插件文件内容无效或读取时发生变化"));
    }
    Ok(raw)
}

fn parse_locale(raw: &str) -> Result<Value> {
    serde_json::from_str::<Value>(raw.trim_start_matches('\u{feff}'))
        .ok()
        .filter(Value::is_object)
        .ok_or(Error::Invalid("插件中文语言文件必须是 JSON 对象"))
}

impl Store {
    pub fn install_plugin(&self, path: &Path) -> Result<PluginInfo> {
        if !path.is_absolute() || path.components().any(|c| c == Component::ParentDir) {
            return Err(Error::Invalid("请选择插件目录的绝对路径"));
        }
        let directory = Directory::open(path)?;
        let manifest = read(directory.file("plugin.json")?, MANIFEST_LIMIT)?;
        let info = parse(&manifest, false)?;
        let js = read(directory.file("index.js")?, SCRIPT_LIMIT)?;
        if js.trim_start_matches('\u{feff}').trim().is_empty() {
            return Err(Error::Invalid("插件入口为空"));
        }
        let locale = match directory.file("zh_CN.json") {
            Ok(file) => read(file, LOCALE_LIMIT)?,
            Err(e) if e.kind() == io::ErrorKind::NotFound => "{}".to_owned(),
            Err(e) => return Err(e.into()),
        };
        parse_locale(&locale)?;
        if self.0.execute("INSERT INTO plugins(name,manifest,js,i18n) VALUES (?,?,?,?) ON CONFLICT(name) DO NOTHING",params![info.name,manifest,js,locale])?!=1 {
            return Err(Error::Invalid("已安装同名插件"));
        }
        Ok(info)
    }

    pub fn plugins(&self) -> Result<Vec<PluginInfo>> {
        let mut query = self
            .0
            .prepare("SELECT manifest,enabled FROM plugins ORDER BY name")?;
        let mut rows = query.query([])?;
        let mut plugins = vec![];
        while let Some(row) = rows.next()? {
            plugins.push(parse(&row.get::<_, String>(0)?, row.get(1)?)?);
        }
        Ok(plugins)
    }

    pub fn set_plugin(&self, name: &str, enabled: bool) -> Result<()> {
        if self.0.execute(
            "UPDATE plugins SET enabled=? WHERE name=?",
            params![enabled, name],
        )? != 1
        {
            return Err(Error::Invalid("插件未安装"));
        }
        Ok(())
    }

    pub fn remove_plugin(&self, name: &str) -> Result<()> {
        if self.0.execute("DELETE FROM plugins WHERE name=?", [name])? != 1 {
            return Err(Error::Invalid("插件未安装"));
        }
        Ok(())
    }

    pub(crate) fn plugin_code(&self, name: &str) -> Result<PluginCode> {
        let (js, locale): (String, String) = self
            .0
            .query_row(
                "SELECT js,i18n FROM plugins WHERE name=? AND enabled=1",
                [name],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .optional()?
            .ok_or(Error::Invalid("插件未安装或已禁用"))?;
        Ok(PluginCode {
            name: name.to_owned(),
            js,
            i18n: parse_locale(&locale)?,
        })
    }
}

#[cfg(test)]
mod tests {
    use crate::Store;
    use std::fs;

    #[test]
    fn code_is_available_only_while_enabled_and_never_rereads_sources() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path();
        fs::write(
            root.join("plugin.json"),
            r#"{"name":"example","version":"1.0"}"#,
        )
        .unwrap();
        fs::create_dir(root.join("i18n")).unwrap();
        fs::write(root.join("i18n/zh_CN.json"), r#"{"notice":"欢迎"}"#).unwrap();
        fs::write(root.join("index.js"), "original script").unwrap();
        let store = Store::open(":memory:").unwrap();
        store.install_plugin(root).unwrap();
        assert!(store.plugin_code("example").is_err());
        fs::write(root.join("index.js"), "updated script").unwrap();
        fs::write(root.join("i18n/zh_CN.json"), "{}").unwrap();
        store.set_plugin("example", true).unwrap();
        assert!(store.install_plugin(root).is_err());
        let code = store.plugin_code("example").unwrap();
        assert_eq!(code.name, "example");
        assert_eq!(code.js, "original script");
        assert_eq!(code.i18n["notice"], "欢迎");
        assert!(
            store
                .0
                .execute("UPDATE plugins SET js='other' WHERE name='example'", [])
                .is_err()
        );
        store.set_plugin("example", false).unwrap();
        assert!(store.plugin_code("example").is_err());
        store.remove_plugin("example").unwrap();
        assert!(store.plugin_code("example").is_err());
    }
}
