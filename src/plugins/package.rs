//! Private code copies and reversible replacements. No plugin code executes here.
use super::{
    Directory, LOCALE_LIMIT, LOCALES, MANIFEST_LIMIT, PluginInfo, SCRIPT_LIMIT, STALE, Storage,
    archive, parse, parse_locale, plugin_data, read,
};
use crate::{Error, Result, Store};
use rusqlite::{OptionalExtension, params};
use serde::{Deserialize, Serialize};
use sha2_10::{Digest, Sha256};
use std::{
    io,
    path::{Component, Path},
};

const SAME: Error = Error::Invalid("与当前安装副本的内容相同，未替换");
const CHANGED: Error = Error::Invalid("插件包与预览不一致，请重新检查");

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Targets {
    backends: Option<Vec<String>>,
    frontends: Option<Vec<String>>,
    min_app_version: Option<String>,
    kernel: Option<serde_json::Value>,
}
fn supported(platforms: Option<&[String]>, target: &str) -> bool {
    platforms.is_none_or(|list| list.is_empty() || list.iter().any(|s| s == "all" || s == target))
}
fn empty() -> Storage {
    Storage {
        token: String::new(),
        keys: 0,
        bytes: 0,
    }
}
#[derive(Debug, Serialize)]
pub struct Previous {
    pub version: String,
    pub author: String,
    pub digest: String,
}
impl Previous {
    pub(super) fn from_row(
        row: &rusqlite::Row<'_>,
        name: &str,
        index: usize,
    ) -> Result<Option<Self>> {
        let Some(manifest) = row.get::<_, Option<String>>(index)? else {
            return Ok(None);
        };
        Ok(Self::parse(&manifest, name, row.get(index + 1)?).ok())
    }
    fn parse(manifest: &str, name: &str, digest: String) -> Result<Self> {
        let info = parse(manifest, false, empty())?;
        if info.name != name {
            return Err(STALE);
        }
        Ok(Self {
            version: info.version,
            author: info.author,
            digest,
        })
    }
}
#[derive(Debug, Serialize)]
pub struct Inspection {
    pub package: PluginInfo,
    pub digest: String,
    pub archive: bool,
    pub min_app_version: Option<String>,
    pub kernel: bool,
    pub current: Option<PluginInfo>,
    pub same: bool,
    pub script_bytes: usize,
}

#[derive(PartialEq)]
pub(super) struct Code {
    pub manifest: String,
    pub js: String,
    pub locale: String,
}
impl Code {
    fn directory(dir: Directory) -> Result<Self> {
        let manifest = read(dir.file("plugin.json")?, MANIFEST_LIMIT)?;
        let js = read(dir.file("index.js")?, SCRIPT_LIMIT)?;
        let mut locale = "{}".to_owned();
        for path in LOCALES {
            match dir.file(path) {
                Ok(file) => {
                    locale = read(file, LOCALE_LIMIT)?;
                    break;
                }
                Err(e) if e.kind() == io::ErrorKind::NotFound => continue,
                Err(e) => return Err(e.into()),
            }
        }
        Ok(Self {
            manifest,
            js,
            locale,
        })
    }
    fn from_row(row: &rusqlite::Row<'_>) -> rusqlite::Result<Self> {
        Ok(Self {
            manifest: row.get(0)?,
            js: row.get(1)?,
            locale: row.get(2)?,
        })
    }
    fn digest(&self) -> String {
        let mut sha = Sha256::new();
        for s in [&self.manifest, &self.js, &self.locale] {
            sha.update((s.len() as u64).to_be_bytes());
            sha.update(s.as_bytes());
        }
        format!("{:x}", sha.finalize())
    }
    fn into_package(self, zip_hash: Option<String>) -> Result<Package> {
        if self.manifest.len() as u64 > MANIFEST_LIMIT
            || self.js.len() as u64 > SCRIPT_LIMIT
            || self.locale.len() as u64 > LOCALE_LIMIT
            || [&self.js, &self.locale, &self.manifest]
                .iter()
                .any(|s| s.contains('\0'))
        {
            return Err(Error::Invalid("插件内容无效或超限"));
        }
        if self.js.trim_start_matches('\u{feff}').trim().is_empty() {
            return Err(Error::Invalid("插件入口为空"));
        }
        parse_locale(&self.locale)?;
        let info = parse(&self.manifest, false, empty())?;
        let targets: Targets = serde_json::from_str(self.manifest.trim_start_matches('\u{feff}'))
            .map_err(|_| Error::Invalid("插件平台声明格式无效"))?;
        let os = if cfg!(target_os = "macos") {
            "darwin"
        } else {
            std::env::consts::OS
        };
        if !supported(targets.frontends.as_deref(), "desktop")
            || !supported(targets.backends.as_deref(), os)
        {
            return Err(Error::Invalid("插件未声明支持当前桌面平台"));
        }
        let inspection = Inspection {
            package: info,
            archive: zip_hash.is_some(),
            digest: zip_hash.unwrap_or_else(|| self.digest()),
            min_app_version: targets.min_app_version,
            kernel: targets.kernel.is_some(),
            current: None,
            same: false,
            script_bytes: self.js.len(),
        };
        Ok(Package {
            code: self,
            inspection,
        })
    }
}
pub struct Package {
    code: Code,
    inspection: Inspection,
}
impl Package {
    // File access and decompression can complete outside the database mutex.
    pub fn open(path: &Path) -> Result<Self> {
        if !path.is_absolute() || path.components().any(|c| c == Component::ParentDir) {
            return Err(Error::Invalid("请选择本地插件目录或 ZIP 文件的绝对路径"));
        }
        match Directory::open(path) {
            Ok(dir) => Code::directory(dir)?.into_package(None),
            Err(_)
                if path
                    .extension()
                    .is_some_and(|e| e.eq_ignore_ascii_case("zip")) =>
            {
                let name = path.file_name().and_then(|s| s.to_str()).ok_or(CHANGED)?;
                let dir = Directory::open(path.parent().ok_or(CHANGED)?)?;
                let (code, digest) = archive::load(dir.file(name)?)?;
                code.into_package(Some(digest))
            }
            Err(e) => Err(e.into()),
        }
    }
}
impl Store {
    pub fn inspect_plugin_package(&self, input: Package) -> Result<Inspection> {
        let Package {
            code,
            mut inspection,
        } = input;
        let name = &inspection.package.name;
        let mut stmt = self.0.prepare(
            "SELECT p.manifest,p.js,p.i18n,p.enabled,s.token,s.keys,s.bytes,b.manifest,b.digest
            FROM plugins p JOIN plugin_storage s USING(name) LEFT JOIN plugin_previous b USING(name) WHERE p.name=?",
        )?;
        let mut rows = stmt.query([name])?;
        if let Some(row) = rows.next()? {
            let old = Code::from_row(row)?;
            let mut current = parse(&old.manifest, row.get(3)?, plugin_data::read(row)?)?;
            if &current.name != name {
                return Err(STALE);
            }
            current.previous = Previous::from_row(row, name, 7)?;
            inspection.current = Some(current);
            inspection.same = old == code;
        }
        Ok(inspection)
    }

    pub(super) fn install_plugin_package(&self, input: Package) -> Result<PluginInfo> {
        self.replace_plugin_package(input, None)
    }
    pub fn apply_plugin_package(
        &self,
        input: Package,
        name: &str,
        digest: &str,
        token: Option<&str>,
    ) -> Result<PluginInfo> {
        if input.inspection.package.name != name || input.inspection.digest != digest {
            return Err(CHANGED);
        }
        self.replace_plugin_package(input, token)
    }
    pub fn rollback_plugin_at(&self, name: &str, token: &str) -> Result<PluginInfo> {
        let (old, digest) = self
            .0
            .query_row(
                "SELECT manifest,js,i18n,digest FROM plugin_previous WHERE name=?",
                [name],
                |r| Ok((Code::from_row(r)?, r.get::<_, String>(3)?)),
            )
            .optional()?
            .ok_or(Error::Invalid("没有可恢复的上一份插件代码"))?;
        let package = old.into_package(None)?;
        if package.inspection.package.name != name || package.inspection.digest != digest {
            return Err(Error::Invalid("回退副本校验失败，未替换当前版本"));
        }
        self.replace_plugin_package(package, Some(token))
    }
    fn replace_plugin_package(&self, input: Package, token: Option<&str>) -> Result<PluginInfo> {
        let Package { code, inspection } = input;
        let mut info = inspection.package;
        let name = &info.name;
        let tx = self.0.unchecked_transaction()?;
        let previous = if let Some(token) = token {
            let (old, storage, raw) = tx
                .query_row(
                    "SELECT p.manifest,p.js,p.i18n,s.token,s.keys,s.bytes,s.files
                     FROM plugins p JOIN plugin_storage s USING(name) WHERE p.name=? AND s.token=?",
                    [name, token],
                    |r| {
                        Ok((
                            Code::from_row(r)?,
                            plugin_data::read(r)?,
                            r.get::<_, String>(6)?,
                        ))
                    },
                )
                .optional()?
                .ok_or(STALE)?;
            if old == code {
                return Err(SAME);
            }
            let digest = old.digest();
            info.previous = Some(Previous::parse(&old.manifest, name, digest.clone())?);
            let files: plugin_data::Files =
                serde_json::from_str(&raw).map_err(|_| Error::Invalid("插件数据损坏，未替换"))?;
            if storage.keys != files.len() || storage.bytes != plugin_data::validate(&files)? {
                return Err(Error::Invalid("插件数据不一致，未替换"));
            }
            // Preserve the immutable-code trigger. Cascades clear the old
            // generation and all old grants before creating a disabled copy.
            if tx.execute("DELETE FROM plugins WHERE name=?", [name])? != 1 {
                return Err(STALE);
            }
            Some((old, storage, raw, digest))
        } else {
            None
        };
        if tx.execute(
            "INSERT INTO plugins(name,manifest,js,i18n) VALUES (?,?,?,?) ON CONFLICT(name) DO NOTHING",
            params![name, code.manifest, code.js, code.locale],
        )? != 1
        {
            return Err(Error::Invalid("已安装同名插件，请重新检查后确认更新"));
        }
        if let Some((old, storage, raw, digest)) = previous {
            if tx.execute(
                "UPDATE plugin_storage SET files=?,keys=?,bytes=? WHERE name=?",
                params![raw, storage.keys, storage.bytes, name],
            )? != 1
            {
                return Err(STALE);
            }
            tx.execute(
                "INSERT INTO plugin_previous(name,manifest,js,i18n,digest) VALUES (?,?,?,?,?)",
                params![name, old.manifest, old.js, old.locale, digest],
            )?;
        }
        info.storage = self.storage(name)?;
        tx.commit()?;
        Ok(info)
    }
}
