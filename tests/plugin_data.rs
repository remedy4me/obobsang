//! Re-enter this executable using the same one-shot worker as the desktop
//! app. No WebView, installed plugin or real user profile is used.
use obobsang::{
    Store,
    plugin_runtime::{self, PluginOutput},
};
use serde_json::json;
use std::{fs, path::Path};

const SCRIPT: &str = r#"
const {Plugin,showMessage}=require("siyuan");
const check = test => { if (!test) throw Error("SDK mismatch"); };
const assertBad = async fn => {
    try { await fn(); } catch (e) { check(e.code === 400 && e.data === null); return; }
    throw Error("expected an SDK rejection");
};
exports.default = class Test extends Plugin {
    async onload() {
        await super.onload();
        check(Object.getOwnPropertyDescriptor(this,"name").writable === false);
        const count = await this.loadData("count.json") || 0;
        showMessage(this.name + ":" + count);
        await this.saveData("count.json",count+1);
        this.addCommand({langKey:"inc",callback:async () => {
            check(this.commands[0].hotkey === "" && this.commands[0].customHotkey === "");
            check((await this.loadData("count.json")) === count+1);
            const obj = {text:"示例😀",flags:[false,null,1.5], n:count+1};
            const result = await this.saveData("../folder/config.json",obj);
            check(result.code===0 && result.msg==="" && result.data===null);
            check(this.data["../folder/config.json"]===obj);
            obj.n = -1;
            const clone = await this.loadData("a/../folder\\config.json");
            check(clone.n===count+1 && clone.text==="示例😀" && clone.flags[0]===false);
            showMessage(this.i18n.inc);
        }});
        this.addCommand({langKey:"read",callback:async()=>{
            const config=await this.loadData("folder/config.json");
            showMessage([config.n,config.text,await this.loadData("end")].join("/"));
        }});
        this.addCommand({langKey:"delete",callback:async()=>{
            const key="folder/config.json";
            await this.loadData(key);
            check((await this.removeData(key)).code===0 && !(key in this.data));
            check(await this.loadData(key)==="");
            this.data[key]="cached";
            check(await this.loadData(key)==="cached");
            check((await this.removeData(key)).code===0);
        }});
        this.addCommand({langKey:"abort",callback:async()=>{
            await this.removeData("folder/config.json");
            await this.saveData("tmp",true);
            throw Error("command failed");
        }});
        this.addCommand({langKey:"fail_end",callback:()=>{ this.fail=true; }});
        this.addCommand({langKey:"reject",callback:()=>{ this.saveData("..",2); }});
        this.addCommand({langKey:"loop",callback:()=>{ while(true){} }});
        this.addCommand({langKey:"limits",callback:async()=>{
            for (const key of ["","..","../",".","/","\\","__proto__","prototype","constructor",
                               "a:drive","a\x00b","中".repeat(81),null,5]) {
                await assertBad(()=>this.loadData(key));
                await assertBad(()=>this.saveData(key,"bad"));
                await assertBad(()=>this.removeData(key));
            }
            const cycle={}; cycle.self=cycle;
            let deep={};
            for(let i=0;i<32;i++) deep={next:deep};
            for(const bad of [undefined,cycle,deep,NaN,Infinity,1n,"x".repeat(65535),"中".repeat(22000)]) {
                await assertBad(()=>this.saveData("count.json",bad));
                check(this.data["count.json"]===count+1);
            }
            const large="x".repeat(65534);
            for(let i=0;i<3;i++) await this.saveData("large"+i,large);
            await assertBad(()=>this.saveData("overflow",large));
            for(let i=0;i<3;i++) await this.removeData("large"+i);
            for(let i=0;i<127;i++) await this.saveData("k"+i,i);
            await assertBad(()=>this.saveData("overflow",1));
            for(let i=0;i<127;i++) await this.removeData("k"+i);
            showMessage("limits ok");
        }});
    }
    onLayoutReady(){showMessage(this.displayName)}
    async onunload(){
        await this.saveData("end","done");
        if(this.fail) throw Error("teardown failed");
    }
}"#;

fn install(db: &Store, root: &Path, name: &str) {
    fs::write(
        root.join("plugin.json"),
        json!({"name":name,"version":"1","displayName":{"zh-CN":"本地"}}).to_string(),
    )
    .unwrap();
    fs::write(root.join("index.js"), SCRIPT).unwrap();
    fs::create_dir_all(root.join("i18n")).unwrap();
    fs::write(root.join("i18n/zh_CN.json"), r#"{"inc":"递增"}"#).unwrap();
    let installed = db.install_plugin(root).unwrap();
    assert_eq!(installed.storage.keys, 0);
    assert!(db.prepare_plugin(name, None).is_err());
    db.set_plugin_at(name, true, &installed.storage.token)
        .unwrap();
    assert!(
        db.prepare_plugin_at(name, None, &installed.storage.token)
            .is_err()
    );
}

fn run(db: &Store, name: &str, command: Option<&str>) -> PluginOutput {
    let task = db.prepare_plugin(name, command.map(String::from)).unwrap();
    let pending = task
        .run()
        .unwrap_or_else(|e| panic!("worker failed at {name} {command:?}: {e}"));
    db.finish_plugin(pending).unwrap()
}

fn storage() {
    let tmp = tempfile::tempdir().unwrap();
    let path = tmp.path().join("db.sqlite");
    let db = Store::open(&path).unwrap();
    install(&db, tmp.path(), "a");
    install(&db, tmp.path(), "b");
    let preview = run(&db, "a", None);
    assert_eq!(preview.commands[0].label, "递增");
    assert_eq!(preview.messages, ["a:0", "本地"]);
    assert_eq!(preview.storage.bytes, 0);
    let first = run(&db, "a", Some("inc"));
    assert_eq!(first.messages, ["a:0", "本地", "递增"]);
    assert_eq!(first.storage.keys, 3);
    assert!(first.storage.bytes > 0);
    assert_ne!(first.storage.token, preview.storage.token);
    assert!(!serde_json::to_string(&first).unwrap().contains("示例"));
    drop(db);

    let db = Store::open(&path).unwrap();
    for key in ["abort", "fail_end", "unknown", "reject", "loop"] {
        assert!(
            db.prepare_plugin("a", Some(key.into()))
                .unwrap()
                .run()
                .is_err(),
            "{key}"
        );
        assert_eq!(run(&db, "a", None).storage.token, first.storage.token);
    }
    assert_eq!(
        run(&db, "a", Some("read")).messages,
        ["a:1", "本地", "1/示例😀/done"]
    );
    assert_eq!(
        run(&db, "b", Some("limits")).messages,
        ["b:0", "本地", "limits ok"]
    );
    assert_eq!(
        run(&db, "b", Some("read")).messages,
        ["b:1", "本地", "//done"]
    );
    assert_eq!(run(&db, "a", Some("delete")).storage.keys, 2);
    assert_eq!(
        run(&db, "a", Some("read")).messages,
        ["a:3", "本地", "//done"]
    );
    assert!(!tmp.path().join("count.json").exists());
}

fn concurrent_windows() {
    let tmp = tempfile::tempdir().unwrap();
    let path = tmp.path().join("db.sqlite");
    let db = Store::open(&path).unwrap();
    let other = Store::open(&path).unwrap();
    install(&db, tmp.path(), "a");
    let prepare = || db.prepare_plugin("a", Some("inc".into())).unwrap();
    // Reject the final SQLite statement after it updates the files. The
    // command output and its new token must both be discarded.
    let control = rusqlite::Connection::open(&path).unwrap();
    control
        .execute_batch(
            "CREATE TRIGGER reject_data AFTER UPDATE OF files ON plugin_storage
        BEGIN SELECT RAISE(ABORT,'simulated write failure'); END;",
        )
        .unwrap();
    let before = run(&db, "a", None).storage.token;
    assert!(db.finish_plugin(prepare().run().unwrap()).is_err());
    control.execute_batch("DROP TRIGGER reject_data").unwrap();
    let after = run(&db, "a", None).storage;
    assert_eq!(after.token, before);
    assert_eq!(after.keys, 0);
    let pending = prepare().run().unwrap();
    let stale = run(&db, "a", None).storage.token;
    let current = run(&other, "a", Some("inc")).storage;
    assert!(db.finish_plugin(pending).is_err());
    assert!(db.remove_plugin_at("a", &stale).is_err());
    assert!(db.set_plugin_at("a", false, &stale).is_err());
    assert!(db.clear_plugin_data("a", &stale).is_err());
    assert!(
        db.prepare_plugin_at("a", Some("inc".into()), &stale)
            .is_err()
    );

    let pending = prepare().run().unwrap();
    other.clear_plugin_data("a", &current.token).unwrap();
    assert!(db.finish_plugin(pending).is_err());
    assert_eq!(run(&db, "a", None).storage.keys, 0);
    let pending = prepare().run().unwrap();
    other.set_plugin("a", false).unwrap();
    other.set_plugin("a", true).unwrap();
    assert!(db.finish_plugin(pending).is_err());
    run(&db, "a", Some("inc"));
    let pending = prepare().run().unwrap();
    other.remove_plugin("a").unwrap();
    install(&other, tmp.path(), "a");
    assert!(db.finish_plugin(pending).is_err());
    assert_eq!(run(&db, "a", None).storage.keys, 0);
}

// Exercise the actual worker across a code replacement. A pending command
// from version 1 must never write into the new generation, even if re-enabled.
fn package_grants() {
    use obobsang::plugins::Package;
    let tmp = tempfile::tempdir().unwrap();
    let db = Store::open(":memory:").unwrap();
    install(&db, tmp.path(), "sample");
    let first = run(&db, "sample", Some("inc"));
    let pending = db
        .prepare_plugin("sample", Some("delete".into()))
        .unwrap()
        .run()
        .unwrap();
    fs::write(
        tmp.path().join("plugin.json"),
        r#"{"name":"sample","version":"2"}"#,
    )
    .unwrap();
    fs::write(
        tmp.path().join("index.js"),
        r#"
        const {Plugin,showMessage}=require("siyuan");
        module.exports=class extends Plugin{
            async onload(){
                const value=await this.loadData("folder/config.json");
                showMessage(String(value.n));
            }
        }"#,
    )
    .unwrap();
    let load = || Package::open(tmp.path()).unwrap();
    let digest = db.inspect_plugin_package(load()).unwrap().digest;
    let next = db
        .apply_plugin_package(load(), "sample", &digest, Some(&first.storage.token))
        .unwrap();
    assert!(db.prepare_plugin("sample", None).is_err());
    db.set_plugin_at("sample", true, &next.storage.token)
        .unwrap();
    assert!(db.finish_plugin(pending).is_err());
    let preview = run(&db, "sample", None);
    assert_eq!(preview.messages, ["1"]);
    let previous = db
        .rollback_plugin_at("sample", &preview.storage.token)
        .unwrap();
    db.set_plugin_at("sample", true, &previous.storage.token)
        .unwrap();
    assert_eq!(run(&db, "sample", None).messages, ["sample:1", "本地"]);
}

#[path = "support/editor_commands.rs"]
mod editor_commands;
#[path = "support/plugin_events.rs"]
mod plugin_events;
#[path = "support/plugin_panels.rs"]
mod plugin_panels;
#[path = "support/plugin_settings.rs"]
mod plugin_settings;
fn main() {
    if std::env::args().nth(1).as_deref() == Some(plugin_runtime::WORKER_FLAG) {
        std::process::exit(if plugin_runtime::worker().is_ok() {
            0
        } else {
            1
        });
    }
    storage();
    concurrent_windows();
    package_grants();
    editor_commands::verify();
    plugin_events::verify();
    plugin_settings::verify();
    plugin_panels::verify();
    println!(
        "plugin_data: isolated SDK, restart, rollback, limits, stale windows, reinstall, settings, command predicates, event menus and panel receipts passed"
    );
}
