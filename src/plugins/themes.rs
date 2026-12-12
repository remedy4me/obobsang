//! Only a bounded projection of theme.json and literal color values may reach
//! the renderer. No stylesheet, script, path or external dependency is loaded.
mod colors;
use super::{Directory, MANIFEST_LIMIT, archive, localized, read, valid_name};
use crate::{Error, Result};
use serde::{Deserialize, Serialize};
use std::{
    collections::BTreeMap,
    path::{Component, Path},
};

const CSS_LIMIT: u64 = 1024 * 1024;
const INVALID: Error = Error::Invalid("主题清单无效，需提供名称、版本和 light 或 dark 模式");
const NO_COLOR: Error = Error::Invalid("未找到支持的 --b3-theme-primary 颜色，请检查主题文件");
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Manifest {
    name: String,
    version: String,
    modes: Vec<String>,
    frontends: Option<Vec<String>>,
    #[serde(default)]
    display_name: BTreeMap<String, String>,
}
#[derive(Debug, Serialize)]
pub struct Theme {
    pub name: String,
    pub title: String,
    pub version: String,
    pub light: Option<BTreeMap<String, String>>,
    pub dark: Option<BTreeMap<String, String>>,
}
fn valid_label(s: &str) -> bool {
    !s.trim().is_empty()
        && s.len() <= 256
        && !s
            .chars()
            .any(|c| c.is_control() || matches!(c,'\u{202a}'..='\u{202e}'|'\u{2066}'..='\u{2069}'))
}
fn project(manifest: Manifest, css: &str) -> Result<Theme> {
    if !valid_name(&manifest.name)
        || !valid_label(&manifest.version)
        || manifest.modes.is_empty()
        || manifest.modes.iter().any(|m| m != "light" && m != "dark")
    {
        return Err(INVALID);
    }
    if manifest.frontends.is_some_and(|frontends| {
        !frontends.is_empty() && !frontends.iter().any(|s| s == "all" || s == "desktop")
    }) {
        return Err(Error::Invalid("主题未声明支持桌面端"));
    }
    if css.len() as u64 > CSS_LIMIT || css.contains('\0') {
        return Err(Error::Invalid("请选择不超过 1 MiB 的有效 theme.css"));
    }
    let label = localized(&manifest.display_name, &manifest.name);
    let title = if valid_label(label) {
        label
    } else {
        &manifest.name
    }
    .to_owned();
    let [light, dark] = colors::extract(css, &manifest.name)?;
    let light = light.filter(|_| manifest.modes.iter().any(|m| m == "light"));
    let dark = dark.filter(|_| manifest.modes.iter().any(|m| m == "dark"));
    if light.is_none() && dark.is_none() {
        return Err(NO_COLOR);
    }
    Ok(Theme {
        name: manifest.name,
        title,
        version: manifest.version,
        light,
        dark,
    })
}
pub fn css(text: &str) -> Result<Theme> {
    project(
        Manifest {
            name: "custom".into(),
            version: "CSS".into(),
            modes: vec!["light".into(), "dark".into()],
            frontends: None,
            display_name: BTreeMap::new(),
        },
        text,
    )
}
pub fn inspect(path: &Path) -> Result<Theme> {
    if !path.is_absolute() || path.components().any(|part| part == Component::ParentDir) {
        return Err(Error::Invalid("请输入本地主题目录或 ZIP 文件的绝对路径"));
    }
    let (manifest, css) = match Directory::open(path) {
        Ok(dir) => (
            read(dir.file("theme.json")?, MANIFEST_LIMIT)?,
            read(dir.file("theme.css")?, CSS_LIMIT)?,
        ),
        Err(_)
            if path
                .extension()
                .is_some_and(|e| e.eq_ignore_ascii_case("zip")) =>
        {
            let name = path.file_name().and_then(|s| s.to_str()).ok_or(INVALID)?;
            let dir = Directory::open(path.parent().ok_or(INVALID)?)?;
            archive::theme(dir.file(name)?, CSS_LIMIT)?
        }
        Err(e) => return Err(e.into()),
    };
    let info: Manifest =
        serde_json::from_str(manifest.trim_start_matches('\u{feff}')).map_err(|_| INVALID)?;
    project(info, &css)
}
