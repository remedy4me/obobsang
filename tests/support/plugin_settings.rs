use super::{Path, Store, fs, json, run};
use serde_json::{Value, from_value};

pub fn verify() {
    let db = Store::open(":memory:").unwrap();
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("examples/settings-plugin");
    let name = "obobsang-settings";
    let disabled = db.install_plugin(&dir).unwrap();
    assert!(
        db.prepare_plugin_settings(name, &disabled.storage.token, None)
            .is_err()
    );
    db.set_plugin(name, true).unwrap();
    let listing = run(&db, name, None);
    assert_eq!(listing.commands[0].label, "显示问候");
    assert!(listing.commands[0].enabled);
    let token = listing.storage.token;
    let preview = db
        .finish_plugin(
            db.prepare_plugin_settings(name, &token, None)
                .unwrap()
                .run()
                .unwrap(),
        )
        .unwrap();
    assert_eq!(preview.storage.token, token);
    let fields = json!(preview.settings.unwrap());
    assert_eq!(fields[0]["title"], "称呼");
    assert_eq!(fields[2]["choices"][1]["value"], "welcome");
    let values = json!(["<a>", "true", "welcome", "一\n二"]);
    let submit = |token: &str, fields: &Value, values: &Value| {
        db.prepare_plugin_settings(
            name,
            token,
            Some(from_value(json!({"fields":fields,"values":values})).unwrap()),
        )
    };
    for bad in [
        json!([]),
        json!(["a", "yes", "welcome", ""]),
        json!(["a", "true", "bogus", ""]),
        json!(["a\nb", "true", "hello", ""]),
        json!(["a", "true", "hello", "中".repeat(5500)]),
    ] {
        assert!(submit(&token, &fields, &bad).is_err());
    }
    let first = submit(&token, &fields, &values).unwrap().run().unwrap();
    let second = submit(&token, &fields, &values).unwrap().run().unwrap();
    let saved = db.finish_plugin(first).unwrap();
    assert_eq!(saved.storage.keys, 1);
    assert_ne!(token, saved.storage.token);
    assert!(db.finish_plugin(second).is_err());
    assert!(submit(&token, &fields, &values).is_err());
    let stale = submit(&saved.storage.token, &fields, &values)
        .unwrap()
        .run()
        .unwrap();
    assert!(db.finish_plugin(stale).is_err());
    assert_eq!(
        run(&db, name, Some("greet")).messages,
        ["欢迎，<a> 🌷\n一\n二"]
    );
    let current = db
        .finish_plugin(
            db.prepare_plugin_settings(name, &saved.storage.token, None)
                .unwrap()
                .run()
                .unwrap(),
        )
        .unwrap();
    assert_eq!(
        json!(
            current
                .settings
                .as_ref()
                .unwrap()
                .iter()
                .map(|f| &f.value)
                .collect::<Vec<_>>()
        ),
        values
    );
    let disable = submit(
        &current.storage.token,
        &json!(current.settings),
        &json!(["", "false", "hello", ""]),
    )
    .unwrap()
    .run()
    .unwrap();
    db.finish_plugin(disable).unwrap();
    assert!(!run(&db, name, None).commands[0].enabled);
    assert!(
        db.prepare_plugin(name, Some("greet".into()))
            .unwrap()
            .run()
            .is_err()
    );
    rollback();
    unsupported();
}

fn rollback() {
    let db = Store::open(":memory:").unwrap();
    let tmp = tempfile::tempdir().unwrap();
    fs::write(
        tmp.path().join("plugin.json"),
        r#"{"name":"prefs","version":"1"}"#,
    )
    .unwrap();
    fs::write(tmp.path().join("index.js"),r#"
    const {Plugin,Setting,showMessage}=require("siyuan");
    module.exports=class extends Plugin {
        async onload(){
            if(typeof fetch!=="undefined" || typeof window!=="undefined" || typeof getSelection!=="undefined")
                throw Error("unauthorized host features");
            await this.saveData("preview",true);
            this.addCommand({langKey:"visible",langText:"Visible",globalCallback:ctx=>showMessage(ctx.focus)});
            this.addCommand({langKey:"hidden",when:()=>false,callback:()=>showMessage("oops")});
            if (typeof document==="undefined") return;
            if(document.body || document.getSelection) throw Error("host access");
            const el=document.createElement("input");
            el.addEventListener("change",e=>showMessage(e.target.value));
            this.setting=new Setting({
                confirmCallback: async ()=>{
                    await this.saveData("test",el.value);
                    if(el.value==="fail") throw Error("cancel");
                    this.fail=el.value==="unload";
                    showMessage("confirm");
                },
                destroyCallback:()=>showMessage("destroy")
            });
            this.setting.addItem({title:"Edit",actionElement:el});
        }
        onunload(){if(this.fail)throw Error("rollback");}
    }"#).unwrap();
    db.install_plugin(tmp.path()).unwrap();
    db.set_plugin("prefs", true).unwrap();
    let listing = run(&db, "prefs", None);
    assert_eq!(listing.commands.len(), 1);
    assert_eq!(listing.commands[0].label, "Visible");
    assert!(
        db.prepare_plugin("prefs", Some("hidden".into()))
            .unwrap()
            .run()
            .is_err()
    );
    let token = listing.storage.token;
    let opened = db
        .finish_plugin(
            db.prepare_plugin_settings("prefs", &token, None)
                .unwrap()
                .run()
                .unwrap(),
        )
        .unwrap();
    assert_eq!(opened.storage.keys, 0);
    let save = |text: &str| {
        let form = from_value(json!({"fields":opened.settings,"values":[text]})).unwrap();
        db.prepare_plugin_settings("prefs", &token, Some(form))
            .unwrap()
            .run()
    };
    assert!(save("fail").is_err());
    assert!(save("unload").is_err());
    assert_eq!(db.plugins().unwrap()[0].storage.keys, 0);
    let result = db.finish_plugin(save("good").unwrap()).unwrap();
    assert_eq!(result.messages, ["good", "confirm", "destroy"]);
    assert_eq!(result.storage.keys, 2);
    assert_eq!(run(&db, "prefs", Some("visible")).messages, ["global"]);
}

fn unsupported() {
    let tmp = tempfile::tempdir().unwrap();
    fs::write(
        tmp.path().join("plugin.json"),
        r#"{"name":"blocked","version":"1"}"#,
    )
    .unwrap();
    for source in [
        "el.type='file'",
        "el.type='password'",
        "el.readOnly=true",
        "el.innerHTML='<script>'",
        "document.createElement('iframe')",
        "el.value='x'.repeat(4097)",
        "el=document.createElement('select');el.add(new Option('left','a'));el.add(new Option('right','a'))",
        "el.addEventListener('click',()=>{})",
        "for(let i=0;i<33;i++)this.setting.addItem({title:'limit',actionElement:document.createElement('input')})",
    ] {
        let db = Store::open(":memory:").unwrap();
        let js = r#"const {Plugin,Setting}=require('siyuan');
        module.exports=class extends Plugin {
            async onload(){
                await this.saveData('hidden','temporary');
                this.setting=new Setting({confirmCallback(){}});
                let el=document.createElement('input');
                CODE;
                this.setting.addItem({title:"Unsupported",actionElement:el});
            }
        }"#
        .replace("CODE", source);
        fs::write(tmp.path().join("index.js"), js).unwrap();
        db.install_plugin(tmp.path()).unwrap();
        db.set_plugin("blocked", true).unwrap();
        let token = &db.plugins().unwrap()[0].storage.token;
        let task = db.prepare_plugin_settings("blocked", token, None).unwrap();
        assert!(
            task.run().and_then(|p| db.finish_plugin(p)).is_err(),
            "{source}"
        );
        assert_eq!(db.plugins().unwrap()[0].storage.keys, 0);
    }
}
