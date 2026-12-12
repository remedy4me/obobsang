//! Offline SiYuan desktop web renderer. This dispatch is for the local webview only,
//! never the read-only compatibility HTTP service. No path comes from a request.
use crate::{Error, Result};
use flate2::read::GzDecoder;
use serde_json::{Value, json};
use std::{
    path::{Path, PathBuf},
    sync::LazyLock,
    time::{SystemTime, UNIX_EPOCH},
};

mod fields;
mod state;
use state::State;

static DEFAULT: LazyLock<Value> = LazyLock::new(|| {
    serde_json::from_str(include_str!("renderer_config/zh-CN.json"))
        .expect("built-in configuration")
});
const BAD: Error = Error::Invalid("此设置暂不支持或值无效");
const DAMAGED: Error = Error::Invalid("本地界面配置损坏或不可用，已保留原文件");

pub struct RendererConfig {
    profile: PathBuf,
}

fn success(data: Value) -> Value {
    json!({"code":0,"msg":"","data":data})
}

fn failure(msg: &str) -> Value {
    json!({"code":-1,"msg":msg,"data":null})
}

fn defaults() -> &'static Value {
    &DEFAULT["data"]["conf"]
}

impl RendererConfig {
    /// Use the application's existing, trusted profile directory.
    pub fn new(profile: &Path) -> Result<Self> {
        if !profile.symlink_metadata()?.is_dir() {
            return Err(DAMAGED);
        }
        Ok(Self {
            profile: profile.canonicalize()?,
        })
    }

    /// Unknown routes fall through to the host. Rejected parameters produce SiYuan
    /// responses. A host IO error must not be retried against a different backend.
    pub fn handle(&self, path: &str, args: &Value) -> Option<Result<Value>> {
        let result = match path {
            "/api/system/getConf" => self.config(),
            "/api/setting/getSection" => self.section(args),
            "/api/system/getEmojiConf" => {
                // Avoid holding a second decoded emoji tree between requests.
                let bytes = include_bytes!("renderer_config/emojis.json.gz");
                serde_json::from_reader(GzDecoder::new(&bytes[..])).map_err(|_| DAMAGED)
            }
            "/api/system/version" => Ok(success(defaults()["system"]["kernelVersion"].clone())),
            "/api/system/getWorkspaceInfo" => Ok(success(json!({
                "workspaceDir":"","siyuanVer": defaults()["system"]["kernelVersion"]
            }))),
            "/api/system/currentTime" => Ok(success(json!(
                SystemTime::now()
                    .duration_since(UNIX_EPOCH)
                    .unwrap_or_default()
                    .as_millis() as u64
            ))),
            "/api/system/bootProgress" => Ok(success(
                json!({"progress":100,"details":"v3.9.0-beta.11 即将完成启动..."}),
            )),
            "/api/system/getChangelog" => Ok(success(json!({"show":false,"html":"","version":""}))),
            "/api/system/getNetwork" => Ok(success(
                json!({"proxy":defaults()["system"]["networkProxy"]}),
            )),
            "/api/system/getCustomFonts" | "/api/system/getSysFonts" => Ok(success(json!([]))),
            "/api/setting/getBootAppearances" => Ok(success(
                json!({"appearances":[],"current":{"provider":"","appearance":""}}),
            )),
            "/api/setting/getPublish" => {
                Ok(success(json!({"port":0,"publish":defaults()["publish"]})))
            }
            "/api/setting/getCloudUser" => Ok(success(Value::Null)),
            "/api/system/ensureOnboarding" | "/api/system/dismissOnboarding" => {
                Ok(success(defaults()["onboarding"].clone()))
            }
            "/api/setting/patch"
            | "/api/setting/setEditorReadOnly"
            | "/api/system/setAppearanceMode"
            | "/api/graph/setGraphConf"
            | "/api/graph/resetGraph"
            | "/api/graph/resetLocalGraph" => self.write(path, args),
            _ => return None,
        };
        Some(match result {
            Err(Error::Invalid(msg)) => Ok(failure(msg)),
            other => other,
        })
    }

    fn config(&self) -> Result<Value> {
        let state = State::load(&self.profile)?;
        let mut result = DEFAULT.clone();
        result["data"]["revision"] = json!(state.revision());
        for (namespace, section) in state.0 {
            result["data"]["conf"][namespace] = section.value;
        }
        Ok(result)
    }

    fn section(&self, args: &Value) -> Result<Value> {
        let namespace = args["namespace"].as_str().ok_or(BAD)?;
        // kernel/api/setting_read.go: preserve the zero values of Go scalar
        // fields. Other pointer fields must be null, not absent.
        if !matches!(
            namespace,
            "appearance"
                | "fileTree"
                | "tag"
                | "editor"
                | "export"
                | "graph"
                | "uiLayout"
                | "keymap"
                | "sync"
                | "search"
                | "flashcard"
                | "ai"
                | "ocr"
                | "secrets"
                | "variables"
                | "bazaar"
                | "stat"
                | "api"
                | "repo"
                | "publish"
                | "onboarding"
                | "snippet"
                | "system"
        ) {
            if namespace.len() > 48 || !namespace.bytes().all(|b| b.is_ascii_alphanumeric()) {
                return Err(BAD);
            }
            return Ok(failure(&format!(
                "unsupported settings namespace: {namespace}"
            )));
        }
        let state = State::load(&self.profile)?;
        let mut conf = defaults().clone();
        for (k, v) in conf.as_object_mut().ok_or(DAMAGED)? {
            if k != namespace
                && !(namespace == "system"
                    && matches!(k.as_str(), "api" | "oidc" | "accessAuthCode" | "readonly"))
            {
                *v = match v {
                    Value::String(_) => Value::String(String::new()),
                    Value::Bool(_) => json!(false),
                    Value::Number(_) => json!(0),
                    _ => Value::Null,
                };
            }
        }
        let mut revision = 0;
        if let Some(section) = state.0.get(namespace) {
            conf[namespace] = section.value.clone();
            revision = section.revision;
        }
        Ok(success(
            json!({"namespace":namespace,"conf":conf,"settingTasks":DEFAULT["data"]["settingTasks"],"revision":revision}),
        ))
    }

    fn write(&self, path: &str, args: &Value) -> Result<Value> {
        let object = args.as_object().ok_or(BAD)?;
        if object.len() > 2 || serde_json::to_vec(args).map_err(|_| BAD)?.len() > state::LIMIT {
            return Err(BAD);
        }
        let (namespace, patch) = match path {
            "/api/setting/patch" if object.len() == 1 => {
                let (key, value) = object.iter().next().ok_or(BAD)?;
                if !matches!(
                    key.as_str(),
                    "appearance"
                        | "editor"
                        | "fileTree"
                        | "export"
                        | "search"
                        | "flashcard"
                        | "keymap"
                        | "ocr"
                ) {
                    return Err(BAD);
                }
                (key.as_str(), value.clone())
            }
            "/api/setting/setEditorReadOnly"
                if object.len() == 1 && args["readonly"].is_boolean() =>
            {
                ("editor", json!({"readOnly":args["readonly"]}))
            }
            "/api/system/setAppearanceMode" if object.len() == 1 && args["mode"].is_u64() => {
                ("appearance", json!({"mode":args["mode"]}))
            }
            "/api/graph/resetGraph" => ("graph", json!({"global":null})),
            "/api/graph/resetLocalGraph" => ("graph", json!({"local":null})),
            "/api/graph/setGraphConf" if args["conf"].is_object() => {
                let kind = args["type"]
                    .as_str()
                    .filter(|k| matches!(*k, "local" | "global"))
                    .ok_or(BAD)?;
                let mut graph = defaults()["graph"].clone();
                fields::apply("graph", &mut graph, &json!({kind:&args["conf"]}))?;
                ("graph", json!({kind:graph[kind]}))
            }
            _ => return Err(BAD),
        };
        let _guard = state::lock(&self.profile)?;
        let mut state = State::load(&self.profile)?;
        let value = state.apply(namespace, &patch)?;
        let output = match path {
            "/api/system/setAppearanceMode" => json!({"appearance":value}),
            "/api/graph/resetGraph" => json!({"conf":value["global"]}),
            "/api/graph/resetLocalGraph" => json!({"conf":value["local"]}),
            "/api/graph/setGraphConf" => value[args["type"].as_str().ok_or(BAD)?].clone(),
            _ => Value::Null,
        };
        state.save(&self.profile)?;
        Ok(success(output))
    }
}
