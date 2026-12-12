//! Each explicit command gets a new QuickJS runtime in a short-lived child.
//! No host functions, module loader, Tauri window or SQLite handle are exposed.
use crate::{Error, Result, Store};
use rquickjs::{Context, Function, Promise, Runtime};
use serde::{Deserialize, Serialize};
use std::{
    io::{self, Read, Write},
    process::{Command, Stdio},
    thread,
    time::{Duration, Instant},
};

#[derive(Serialize, Deserialize)]
pub struct Invocation {
    source: String,
    options: String,
    selected: Option<String>,
}

#[derive(Serialize, Deserialize, Debug)]
pub struct PluginOutput {
    pub commands: Vec<PluginCommand>,
    pub messages: Vec<String>,
}
#[derive(Serialize, Deserialize, Debug)]
pub struct PluginCommand {
    pub key: String,
    pub label: String,
}

const LIMIT: u64 = 512 * 1024;
const FAILURE: Error = Error::Invalid("插件运行失败，可能使用了不支持的功能或超出资源限制");
pub const WORKER_FLAG: &str = "--obobsang-plugin-worker";

impl Store {
    pub fn prepare_plugin(&self, name: &str, selected: Option<String>) -> Result<Invocation> {
        let code = self.plugin_code(name)?;
        let meta = self
            .plugins()?
            .into_iter()
            .find(|p| p.name == name && p.enabled)
            .ok_or(FAILURE)?;
        let options =
            serde_json::json!({"name":code.name,"i18n":code.i18n,"displayName":meta.title})
                .to_string();
        Ok(Invocation {
            source: code.js,
            options,
            selected,
        })
    }
}

impl Invocation {
    fn evaluate(self) -> Result<PluginOutput> {
        let runtime = Runtime::new().map_err(|_| FAILURE)?;
        runtime.set_memory_limit(64 << 20);
        runtime.set_max_stack_size(384 << 10);
        let deadline = Instant::now() + Duration::from_millis(500);
        runtime.set_interrupt_handler(Some(Box::new(move || Instant::now() >= deadline)));
        let context = Context::full(&runtime).map_err(|_| FAILURE)?;
        let result = context
            .with(|ctx| -> rquickjs::Result<String> {
                let runner: Function = ctx.eval(include_str!("plugin_host.js"))?;
                let promise: Promise = runner.call((self.source, self.options, self.selected))?;
                promise.finish()
            })
            .map_err(|_| FAILURE)?;
        if result.len() as u64 > LIMIT {
            return Err(FAILURE);
        }
        let output: PluginOutput = serde_json::from_str(&result).map_err(|_| FAILURE)?;
        if output.commands.len() > 100 || output.messages.len() > 32 {
            return Err(FAILURE);
        }
        Ok(output)
    }

    pub fn run(self) -> Result<PluginOutput> {
        let mut child = Command::new(std::env::current_exe()?)
            .arg(WORKER_FLAG)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()?;
        let mut input = child.stdin.take().ok_or(FAILURE)?;
        let output = child.stdout.take().ok_or(FAILURE)?;
        // Read concurrently so a long message cannot block the worker on a full pipe.
        let reader = thread::spawn(move || {
            let mut bytes = Vec::new();
            output.take(LIMIT + 1).read_to_end(&mut bytes)?;
            Ok::<_, io::Error>(bytes)
        });
        let writer = thread::spawn(move || serde_json::to_writer(&mut input, &self));
        let deadline = Instant::now() + Duration::from_secs(3);
        let status = loop {
            if let Some(status) = child.try_wait()? {
                break status;
            }
            if Instant::now() >= deadline {
                let _ = child.kill();
                let _ = child.wait();
                return Err(Error::Invalid("插件运行超时"));
            }
            thread::sleep(Duration::from_millis(10));
        };
        let bytes = reader.join().map_err(|_| FAILURE)??;
        writer.join().map_err(|_| FAILURE)?.map_err(|_| FAILURE)?;
        if !status.success() || bytes.len() as u64 > LIMIT {
            return Err(FAILURE);
        }
        serde_json::from_slice(&bytes).map_err(|_| FAILURE)
    }
}

pub fn worker() -> Result<()> {
    let mut input = Vec::new();
    io::stdin().lock().take(128 << 20).read_to_end(&mut input)?;
    let request: Invocation = serde_json::from_slice(&input).map_err(|_| FAILURE)?;
    drop(input);
    let out = request.evaluate()?;
    let data = serde_json::to_vec(&out).map_err(|_| FAILURE)?;
    io::stdout().lock().write_all(&data)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    fn run(src: &str, selected: Option<&str>) -> Result<PluginOutput> {
        Invocation {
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
