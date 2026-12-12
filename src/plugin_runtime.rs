//! Each explicit command gets a new QuickJS runtime in a short-lived child.
//! No host functions, module loader, Tauri window or SQLite handle are exposed.
pub mod editor;
use crate::{
    Error, Result, Store,
    plugin_data::{self, Files, STALE, Storage},
};
use rquickjs::{Context, Function, Promise, Runtime};
use serde::{Deserialize, Serialize};
use std::{
    io::{self, Read, Write},
    sync::{
        Arc,
        atomic::{AtomicIsize, Ordering},
    },
    time::{Duration, Instant},
};

// Only this part crosses the process boundary. A worker cannot choose the
// target plugin, make a preview writable or supply a newer revision.
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Request {
    source: String,
    options: String,
    selected: Option<String>,
    snapshot: String,
    selection: Option<String>,
}

struct Origin {
    name: String,
    token: String,
    original: Files,
    command: Option<String>,
}

pub struct Invocation {
    origin: Origin,
    request: Request,
}

pub struct Pending {
    origin: Origin,
    result: WorkerOutput,
}

#[derive(Serialize, Deserialize, Debug)]
#[serde(deny_unknown_fields)]
struct WorkerOutput {
    commands: Vec<PluginCommand>,
    messages: Vec<String>,
    files: Files,
    replacement: Option<String>,
}

#[derive(Serialize, Debug)]
pub struct PluginOutput {
    pub commands: Vec<PluginCommand>,
    pub messages: Vec<String>,
    pub storage: Storage,
}

#[derive(Serialize, Deserialize, Debug)]
#[serde(deny_unknown_fields)]
pub struct PluginCommand {
    pub key: String,
    pub label: String,
    pub editor: bool,
    pub generic: bool,
}

// JSON-encoded file strings can expand to twice the storage quota. Retain
// the previous independent limit on the visible commands and messages.
const LIMIT: u64 = 1152 * 1024;
const FAILURE_MESSAGE: &str = "插件运行失败，可能使用了不支持的功能或超出资源限制";
const FAILURE: Error = Error::Invalid(FAILURE_MESSAGE);
pub const WORKER_FLAG: &str = "--obobsang-plugin-worker";

fn valid_key(key: &str) -> bool {
    !key.trim().is_empty()
        && key.encode_utf16().count() <= 128
        && !key.chars().any(char::is_control)
}

impl WorkerOutput {
    fn check(&self, selected: Option<&str>) -> Result<()> {
        let mut seen = std::collections::HashSet::new();
        if self.commands.len() > 100
            || self.messages.len() > 32
            || self.commands.iter().any(|c| {
                (!c.editor && !c.generic)
                    || !valid_key(&c.key)
                    || c.label.encode_utf16().count() > 256
                    || !seen.insert(c.key.as_str())
            })
            || selected.is_some_and(|key| !seen.contains(key))
            || self
                .messages
                .iter()
                .any(|m| m.encode_utf16().count() > 2048)
            || serde_json::to_vec(&(&self.commands, &self.messages))
                .map_err(|_| FAILURE)?
                .len()
                > 512 * 1024
        {
            return Err(FAILURE);
        }
        plugin_data::validate(&self.files)?;
        Ok(())
    }
}

impl Store {
    pub fn prepare_plugin_at(
        &self,
        name: &str,
        selected: Option<String>,
        token: &str,
    ) -> Result<Invocation> {
        let request = self.prepare_plugin(name, selected)?;
        if request.origin.token != token {
            return Err(STALE);
        }
        Ok(request)
    }

    pub fn prepare_plugin(&self, name: &str, selected: Option<String>) -> Result<Invocation> {
        if selected.as_deref().is_some_and(|key| !valid_key(key)) {
            return Err(FAILURE);
        }
        let code = self.plugin_code(name)?;
        let options =
            serde_json::json!({"name":code.name,"i18n":code.i18n,"displayName":code.title})
                .to_string();
        let snapshot = serde_json::to_string(&code.files).map_err(|_| FAILURE)?;
        Ok(Invocation {
            origin: Origin {
                name: code.name,
                token: code.token,
                original: code.files,
                command: selected.clone(),
            },
            request: Request {
                source: code.js,
                options,
                selected,
                snapshot,
                selection: None,
            },
        })
    }

    pub fn finish_plugin(&self, pending: Pending) -> Result<PluginOutput> {
        let Pending { origin, result } = pending;
        result.check(origin.command.as_deref())?;
        if result.replacement.is_some()
            || origin
                .command
                .as_ref()
                .is_some_and(|key| !result.commands.iter().any(|c| c.key == *key && c.generic))
        {
            return Err(FAILURE);
        }
        let storage = if origin.command.is_some() && origin.original != result.files {
            self.save_plugin_data(&origin.name, &origin.token, &result.files)?
        } else {
            let current = self.storage(&origin.name)?;
            if current.token != origin.token {
                return Err(STALE);
            }
            current
        };
        Ok(PluginOutput {
            commands: result.commands,
            messages: result.messages,
            storage,
        })
    }
}

impl Invocation {
    pub fn run(self) -> Result<Pending> {
        let result = crate::worker::invoke(
            self.request,
            WORKER_FLAG,
            LIMIT,
            FAILURE_MESSAGE,
            "插件运行超时",
        )?;
        Ok(Pending {
            origin: self.origin,
            result,
        })
    }
}

impl Request {
    fn evaluate(self) -> Result<WorkerOutput> {
        let runtime = Runtime::new().map_err(|_| FAILURE)?;
        runtime.set_memory_limit(64 << 20);
        runtime.set_max_stack_size(384 << 10);
        let deadline = Instant::now() + Duration::from_millis(500);
        runtime.set_interrupt_handler(Some(Box::new(move || Instant::now() >= deadline)));
        let rejected = Arc::new(AtomicIsize::new(0));
        let counter = rejected.clone();
        runtime.set_host_promise_rejection_tracker(Some(Box::new(move |_, _, _, handled| {
            counter.fetch_add(if handled { -1 } else { 1 }, Ordering::Relaxed);
        })));
        let context = Context::full(&runtime).map_err(|_| FAILURE)?;
        let result = context
            .with(|ctx| -> rquickjs::Result<String> {
                let runner: Function = ctx.eval(include_str!("plugin_host.js"))?;
                let promise: Promise = runner.call((
                    self.source,
                    self.options,
                    self.selected,
                    self.snapshot,
                    self.selection,
                ))?;
                promise.finish()
            })
            .map_err(|_| FAILURE)?;
        if result.len() as u64 > LIMIT
            || rejected.load(Ordering::Relaxed) != 0
            || runtime.is_job_pending()
        {
            return Err(FAILURE);
        }
        serde_json::from_str(&result).map_err(|_| FAILURE)
    }
}

pub fn worker() -> Result<()> {
    let mut input = Vec::new();
    io::stdin().lock().take(128 << 20).read_to_end(&mut input)?;
    let request: Request = serde_json::from_slice(&input).map_err(|_| FAILURE)?;
    drop(input);
    let out = request.evaluate()?;
    let data = serde_json::to_vec(&out).map_err(|_| FAILURE)?;
    io::stdout().lock().write_all(&data)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    fn run(src: &str, selected: Option<&str>) -> Result<WorkerOutput> {
        Request {
            snapshot: "{}".into(),
            selection: None,
            source: src.to_owned(),
            options: r#"{"name":"local","displayName":"本地","i18n":{"hello":"问候"}}"#.into(),
            selected: selected.map(String::from),
        }
        .evaluate()
    }
    #[test]
    fn commands_and_lifecycle() {
        let js = r#"const { Plugin, showMessage }=require("siyuan");
            exports.default=class extends Plugin{
                async onload(){this.addCommand({langKey:"hello",callback:async()=>showMessage(this.name)})}
                onLayoutReady(){showMessage(this.displayName)}
                onunload(){showMessage("结束")}
            }"#;
        let out = run(js, None).unwrap();
        assert_eq!(out.commands[0].label, "问候");
        assert_eq!(out.messages, ["本地", "结束"]);
        assert_eq!(
            run(js, Some("hello")).unwrap().messages,
            ["本地", "local", "结束"]
        );
        assert!(run(js, Some("invalid")).is_err());
    }
    #[test]
    fn no_host_or_browser_apis() {
        assert!(run("require('fs')", None).is_err());
        let code = r#"const { Plugin,showMessage }=require('siyuan');
          module.exports=class extends Plugin {onload(){
          for(const key of ['window','document','fetch','__TAURI__','process','XMLHttpRequest','std','os']){
            if(key in globalThis)throw Error(key)
          }
          showMessage('ok')}} "#;
        assert_eq!(run(code, None).unwrap().messages, ["ok"]);
    }
    #[test]
    fn rejects_non_terminating_synchronous_script() {
        assert!(run("while(true){}", None).is_err());
    }
}
