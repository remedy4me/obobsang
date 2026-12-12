use super::{Path, Store, fs, json, run};
use obobsang::plugin_runtime::panel::{Kind, Panels, Preview, Role, Step};

fn token(db: &Store) -> String {
    db.plugins().unwrap().remove(0).storage.token
}
fn fixture() -> (Store, Panels) {
    let db = Store::open(":memory:").unwrap();
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("examples/panel-plugin");
    let installed = db.install_plugin(&dir).unwrap();
    assert!(
        db.prepare_plugin_panel(&installed.name, &installed.storage.token, &[])
            .is_err()
    );
    db.set_plugin(&installed.name, true).unwrap();
    (db, Panels::default())
}
const NAME: &str = "obobsang-reading";
fn view(db: &Store, panels: &Panels, steps: &[Step]) -> Preview {
    let result = db
        .prepare_plugin_panel(NAME, &token(db), steps)
        .unwrap()
        .run()
        .unwrap();
    panels.preview(db, "main", result).unwrap()
}
fn click(p: &Preview, index: usize) -> Step {
    Step {
        screen: p.screen.clone(),
        index,
    }
}
fn sample() {
    let (db, panels) = fixture();
    let prior = token(&db);
    assert_eq!(run(&db, NAME, None).commands[0].label, "查看阅读次数");
    let home = view(&db, &panels, &[]);
    assert_eq!(home.screen.kind, Kind::Home);
    assert_eq!(
        home.screen
            .entries
            .iter()
            .map(|r| r.role)
            .collect::<Vec<_>>(),
        [Role::Top, Role::Context, Role::Dock]
    );
    assert!(home.receipt.is_none());
    let first = click(&home, 0);
    let menu = view(&db, &panels, std::slice::from_ref(&first));
    assert_eq!(menu.screen.kind, Kind::Menu);
    assert_eq!(menu.screen.rows[1].role, Role::Separator);
    assert_eq!(menu.screen.rows[4].depth, 1);
    assert!(!menu.screen.rows[4].enabled);
    assert!(
        db.prepare_plugin_panel(NAME, &prior, &[first.clone(), click(&menu, 7)])
            .is_err()
    );
    let mut forged = click(&menu, 7);
    forged.screen.rows[4].enabled = true;
    assert!(
        db.prepare_plugin_panel(NAME, &prior, &[first.clone(), forged])
            .unwrap()
            .run()
            .is_err()
    );
    let tab = view(&db, &panels, &[first.clone(), click(&menu, 3)]);
    assert_eq!(tab.screen.kind, Kind::Tab);
    assert_eq!(tab.screen.rows[1].text, "已阅读 0 次");
    let action = [first.clone(), click(&menu, 3), click(&tab, 5)];
    let pending = view(&db, &panels, &action);
    let receipt = pending.receipt.unwrap();
    assert_eq!(pending.changes.len(), 1);
    assert_eq!(pending.changes[0].key, "reading.json");
    assert_eq!(pending.changes[0].before, None);
    assert_eq!(pending.messages, ["已阅读 1 次"]);
    assert_eq!(run(&db, NAME, Some("status")).messages, ["已阅读 0 次"]);
    assert!(panels.apply(&db, "other", &receipt).is_err());
    panels.cancel("main", &receipt);
    assert!(panels.apply(&db, "main", &receipt).is_err());
    let pending = view(&db, &panels, &action);
    let receipt = pending.receipt.unwrap();
    let saved = panels.apply(&db, "main", &receipt).unwrap();
    assert_eq!(saved.keys, 1);
    assert!(panels.apply(&db, "main", &receipt).is_err());
    assert!(db.prepare_plugin_panel(NAME, &prior, &[]).is_err());
    let dock = view(&db, &panels, &[click(&home, 2)]);
    assert_eq!(dock.screen.kind, Kind::Dock);
    assert_eq!(dock.screen.rows[1].text, "已阅读 1 次");
    let context = view(&db, &panels, &[click(&home, 1)]);
    assert_eq!(context.screen.rows[0].text, "清空计数");
    let path = [click(&home, 1), click(&context, 3)];
    let reset = view(&db, &panels, &path);
    assert_eq!(reset.changes[0].after, None);
    let receipt = reset.receipt.unwrap();
    db.clear_plugin_data(NAME, &saved.token).unwrap();
    assert!(panels.apply(&db, "main", &receipt).is_err());
    let grant = view(&db, &panels, &action).receipt.unwrap();
    db.set_plugin(NAME, false).unwrap();
    db.set_plugin(NAME, true).unwrap();
    assert!(panels.apply(&db, "main", &grant).is_err());
    assert!(
        db.prepare_plugin_panel(NAME, &token(&db), &vec![first; 9])
            .is_err()
    );
}
fn install(source: &str) -> Store {
    let t = tempfile::tempdir().unwrap();
    fs::write(
        t.path().join("plugin.json"),
        json!({"name":NAME,"version":"1"}).to_string(),
    )
    .unwrap();
    fs::write(t.path().join("index.js"), source).unwrap();
    let db = Store::open(":memory:").unwrap();
    db.install_plugin(t.path()).unwrap();
    db.set_plugin(NAME, true).unwrap();
    db
}
fn boundaries() {
    let db = install(
        r#"
        const {Plugin,showMessage,getActiveEditor,insertContent}=require("siyuan");
        module.exports=class extends Plugin{
            async onload(){
                if(typeof window!=="undefined" || typeof document.querySelector!=="undefined" ||
                    typeof fetch!=="undefined" || typeof process!=="undefined" || typeof __TAURI__!=="undefined" ||
                    getActiveEditor()!==undefined || insertContent({data:"x"}).status!=="no-editor")throw Error();
                await this.saveData("startup",true);
                this.addTopBar({id:"x",title:"old",icon:"iconBook",callback:()=>showMessage("old")});
                this.addTopBar({id:"y",title:"remove",icon:"iconClock"});
                this.removeTopBar("y");
                this.addTopBar({id:"x",title:"<img src=x>",icon:"iconClock",callback:async()=>{
                    await this.saveData("explicit",true);
                    showMessage("<b>text</b>");
                }});
            }
            async onunload(){await this.saveData("cleanup",true);}
        }"#,
    );
    let panels = Panels::default();
    let home = view(&db, &panels, &[]);
    assert_eq!(home.screen.entries.len(), 1);
    assert!(home.receipt.is_none());
    assert_eq!(db.plugins().unwrap()[0].storage.keys, 0);
    let result = view(&db, &panels, &[click(&home, 0)]);
    assert_eq!(result.messages, ["<b>text</b>"]);
    assert_eq!(result.changes.len(), 1);
    assert_eq!(result.changes[0].key, "explicit");
    let receipt = result.receipt.unwrap();
    panels.close("main");
    assert!(panels.apply(&db, "main", &receipt).is_err());
    assert_eq!(db.plugins().unwrap()[0].storage.keys, 0);
    for body in [
        "this.element.innerHTML='<img>'",
        "document.createElement('iframe')",
        "document.createElement('a')",
        "const m=new Menu();m.addItem({label:'bad',element:{}})",
        "await openTab({doc:{id:'test'}})",
        "await openTab({custom:{id:'other-plugin',title:'x'}})",
        "this.element.textContent='t'.repeat(16385)",
        "this.element.append(this.element)",
        "for(let i=0;i<97;i++)this.element.append('x')",
        "throw Error('rollback')",
        "while(true){}",
    ] {
        let source = format!(
            r#"const {{Plugin,Menu,openTab}}=require("siyuan");
            module.exports=class extends Plugin{{onload(){{
                const plugin=this;
                this.addDock({{type:"d",config:{{title:"dock"}},async init(){{
                    await plugin.saveData("transient",true);
                    {body}
                }}}})
            }}}}"#
        );
        let db = install(&source);
        let home = view(&db, &panels, &[]);
        let pending = db
            .prepare_plugin_panel(NAME, &token(&db), &[click(&home, 0)])
            .unwrap()
            .run();
        assert!(
            pending
                .and_then(|result| panels.preview(&db, "main", result))
                .is_err(),
            "{body}"
        );
        assert_eq!(db.plugins().unwrap()[0].storage.keys, 0);
    }
}

fn replay_and_conflicts() {
    let db = install(
        r#"
        const {Plugin,Menu}=require("siyuan");
        module.exports=class extends Plugin {
            onLayoutReady(){
                this.addTopBar({icon:"iconBook",title:"first",callback:async()=>{
                    await this.saveData("first",true);
                    const menu=new Menu();
                    menu.addItem({label:"second",click:()=>this.saveData("second",true)});
                    menu.open({});
                }});
            }
        }"#,
    );
    let panels = Panels::default();
    let home = view(&db, &panels, &[]);
    let first = click(&home, 0);
    let menu = view(&db, &panels, std::slice::from_ref(&first));
    let receipt = menu.receipt.clone().unwrap();
    let path = [first, click(&menu, 1)];
    // A reconstructed prefix runs only to re-create the menu closures. Even
    // a forged client cannot include prefix writes in the final approval.
    let last = view(&db, &panels, &path);
    assert_eq!(last.changes.len(), 1);
    assert_eq!(last.changes[0].key, "second");
    assert!(panels.apply(&db, "main", &receipt).is_err());
    let pending = db
        .prepare_plugin_panel(NAME, &token(&db), &path)
        .unwrap()
        .run()
        .unwrap();
    let other = panels.preview(&db, "other", pending).unwrap();
    let pending = db
        .prepare_plugin_panel(NAME, &token(&db), &path)
        .unwrap()
        .run()
        .unwrap();
    let saved = panels.apply(&db, "main", &last.receipt.unwrap()).unwrap();
    assert_eq!(saved.keys, 1);
    assert!(panels.preview(&db, "third", pending).is_err());
    assert!(panels.apply(&db, "other", &other.receipt.unwrap()).is_err());
}

pub fn verify() {
    replay_and_conflicts();
    sample();
    boundaries();
}
