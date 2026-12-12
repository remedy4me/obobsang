use super::run;
use obobsang::{
    Draft, Store,
    plugin_runtime::editor::{MenuScope, Preview, Selection, Sessions},
};
use serde_json::json;
use std::{fs, path::Path};

const NAME: &str = "obobsang-events";
const BLOCK: &str = "20261001000000-text001";
fn pick(id: i64, path: Option<Vec<usize>>, start: usize, text: &str) -> Selection {
    Selection {
        id,
        revision: 1,
        path,
        start,
        end: start + text.encode_utf16().count(),
        text: text.into(),
    }
}
fn scope(id: &str, ty: &str) -> MenuScope {
    MenuScope::ClickBlockicon {
        id: id.into(),
        block_type: ty.into(),
    }
}
fn draft(body: &str) -> Draft {
    Draft {
        title: "not shared".into(),
        body: body.into(),
    }
}
fn click(s: &Sessions, db: &Store, receipt: &str, i: usize) -> obobsang::Result<Preview> {
    let work = s.prepare_menu_click(db, "main", receipt, i)?;
    s.preview(db, "main", work.run()?)
}
pub(super) fn verify() {
    use MenuScope::OpenMenuContent;
    let tmp = tempfile::tempdir().unwrap();
    let file = tmp.path().join("db.sqlite");
    let db = Store::open(&file).unwrap();
    let mut other = Store::open(&file).unwrap();
    let plugin = db
        .install_plugin(&Path::new(env!("CARGO_MANIFEST_DIR")).join("examples/event-plugin"))
        .unwrap();
    let body = "before\r\n😀a<& after";
    let id = db.create(1, draft(body)).unwrap();
    let choice = || pick(id, None, 7, "😀a<&");
    assert!(
        db.prepare_editor_menu(NAME, &plugin.storage.token, choice(), OpenMenuContent)
            .is_err()
    );
    db.set_plugin(NAME, true).unwrap();
    let commands = run(&db, NAME, None);
    let token = &commands.storage.token;
    assert_eq!(commands.commands[0].label, "给选区加引号");
    let sessions = Sessions::default();
    let open = |s, scope| {
        let work = db.prepare_editor_menu(NAME, token, s, scope)?;
        sessions.preview(&db, "main", work.run()?)
    };
    let menu = || open(choice(), OpenMenuContent).unwrap().receipt.unwrap();
    let empty = open(pick(id, None, 0, ""), OpenMenuContent).unwrap();
    assert!(empty.receipt.is_none() && empty.menu.unwrap().iter().all(|r| !r.enabled));
    assert!(open(pick(id, None, 7, "😀x<&"), OpenMenuContent).is_err());
    let first = open(choice(), OpenMenuContent).unwrap();
    assert!(first.replacement.is_none());
    let rows = first.menu.unwrap();
    assert_eq!(rows.len(), 4);
    assert!(rows[0].enabled && rows[0].text == "给选区加引号");
    assert!(!rows[1].enabled && !rows[2].enabled && rows[3].depth == 1);
    let key = first.receipt.unwrap();
    assert!(sessions.apply(&db, "main", id, &key).is_err());
    for i in [1, 2, usize::MAX] {
        let key = menu();
        assert!(click(&sessions, &db, &key, i).is_err());
        assert!(click(&sessions, &db, &key, 0).is_err());
    }
    let key = menu();
    sessions.cancel("main", &key);
    assert!(click(&sessions, &db, &key, 0).is_err());
    let old = menu();
    let key = menu();
    assert!(click(&sessions, &db, &old, 0).is_err());
    assert!(sessions.prepare_menu_click(&db, "other", &key, 0).is_err());
    let preview = click(&sessions, &db, &key, 0).unwrap();
    assert_eq!(preview.replacement.as_deref(), Some("「😀a<&」"));
    assert!(preview.menu.is_none());
    assert!(click(&sessions, &db, &key, 0).is_err());
    let saved = preview.receipt.unwrap();
    assert!(click(&sessions, &db, &saved, 0).is_err());
    assert_eq!(db.get(id).unwrap().body, body);
    let approved = click(&sessions, &db, &menu(), 3).unwrap().receipt.unwrap();
    assert_eq!(sessions.apply(&db, "main", id, &approved).unwrap(), 2);
    assert!(sessions.apply(&db, "main", id, &approved).is_err());
    assert_eq!(db.get(id).unwrap().body, "before\r\n😀A<& after");
    db.restore(id, 2, 1).unwrap();
    assert_eq!(db.get(id).unwrap().body, body);
    let src=json!({"Type":"NodeDocument","ID":"20261001000000-abcdefg","Spec":"2","Children":[
        {"Type":"NodeParagraph","ID":BLOCK,"Children":[
          {"Type":"NodeTextMark","TextMarkType":"strong","TextMarkTextContent":"A😀&lt;&amp;"}]},
        {"Type":"NodeParagraph","ID":"20261001000000-text002","Children":[
          {"Type":"NodeText","Data":"a"},{"Type":"NodeTextMark","TextMarkType":"tag","TextMarkTextContent":"private"}]}]}).to_string();
    let rich = other.import(1, vec![src.clone()]).unwrap()[0];
    let whole = || pick(rich, Some(vec![0, 0]), 0, "A😀<&");
    let grant = || scope(BLOCK, "NodeParagraph");
    assert!(open(whole(), scope(BLOCK, "NodeHeading")).is_err());
    assert!(open(whole(), scope("20261001000000-text002", "NodeParagraph")).is_err());
    assert!(open(pick(rich, Some(vec![0, 0]), 0, "A😀<"), grant()).is_err());
    assert!(open(pick(rich, Some(vec![0, 0]), 1, "😀<&"), grant()).is_err());
    assert!(
        open(
            pick(rich, Some(vec![1, 0]), 0, "a"),
            scope("20261001000000-text002", "NodeParagraph")
        )
        .is_err()
    );
    let menu = || open(whole(), grant()).unwrap().receipt.unwrap();
    let info = click(&sessions, &db, &menu(), 0).unwrap();
    assert_eq!(info.messages, [format!("NodeParagraph · {BLOCK}")]);
    assert!(info.receipt.is_none());
    let approved = click(&sessions, &db, &menu(), 1).unwrap().receipt.unwrap();
    sessions.apply(&db, "main", rich, &approved).unwrap();
    let doc = db.document(rich, 2).unwrap();
    let leaf = &doc["Children"][0]["Children"][0];
    assert_eq!(leaf["TextMarkType"], "strong");
    assert_eq!(leaf["TextMarkTextContent"], "【待核对】A😀&lt;&amp;");
    assert_eq!(db.original(rich).unwrap(), src);

    let stale = || {
        let id = db.create(1, draft("a")).unwrap();
        (
            id,
            open(pick(id, None, 0, "a"), OpenMenuContent)
                .unwrap()
                .receipt
                .unwrap(),
        )
    };
    let (id, key) = stale();
    other.save(id, 1, draft("x")).unwrap();
    assert!(click(&sessions, &db, &key, 0).is_err());
    let (id, key) = stale();
    let running = sessions.prepare_menu_click(&db, "main", &key, 0).unwrap();
    other.save(id, 1, draft("y")).unwrap();
    assert!(
        sessions
            .preview(&db, "main", running.run().unwrap())
            .is_err()
    );
    let (id, key) = stale();
    let apply = click(&sessions, &db, &key, 0).unwrap().receipt.unwrap();
    other.save(id, 1, draft("z")).unwrap();
    assert!(sessions.apply(&db, "main", id, &apply).is_err());
    assert_eq!(db.get(id).unwrap().body, "z");
    let (_, key) = stale();
    other.set_plugin(NAME, false).unwrap();
    other.set_plugin(NAME, true).unwrap();
    assert!(click(&sessions, &db, &key, 0).is_err());
    hostile();
}
fn hostile() {
    let db = Store::open(":memory:").unwrap();
    let dir = tempfile::tempdir().unwrap();
    let name = "event-limit";
    fs::write(
        dir.path().join("plugin.json"),
        json!({"name":name,"version":"1","displayName":{"default":"Events"}}).to_string(),
    )
    .unwrap();
    fs::write(dir.path().join("index.js"),r#"
    const {Plugin,getActiveEditor,insertContent}=require("siyuan");
    function check(value){if(!value)throw Error("unexpected access")}
    module.exports=class extends Plugin{
      onload(){
        check(!globalThis.getSelection?.() && !getActiveEditor());
        this.eventBus.on("open-menu-content",({detail:d})=>{
            const s=d.range.toString();
            check(!d.blockElements && !d.element.dataset && !d.protyle.block && !d.range.startContainer);
            check(!document.body && !document.querySelector && !globalThis.__TAURI__ && !globalThis.fetch);
            check(s===d.element.innerText && s===getSelection().toString());
            check(getActiveEditor().protyle===d.protyle);
            check(insertContent({data:"no"}).status==="no-editor");
            d.range.deleteContents();
            check(s===d.range.toString());
            this.saveData("copy",s);
            if (s==="rows")for(let i=0;i<97;i++)d.menu.addItem({label:"x"});
            if (s==="listeners")for(let i=0;i<257;i++)this.eventBus.on("x",()=>{});
            if (s==="flood")for(let i=0;i<1025;i++)this.eventBus.emit("x");
            if (s==="bind")d.menu.addItem({label:"x",bind(){}});
            if (s==="async")return Promise.resolve();
            d.menu.addItem({label:s,click:async()=>{
                insertContent({data:"again"});
                await this.saveData("hidden",s);
                if(s==="abort")throw Error("discard");
            }});
        });
      }
      onunload(){check(!globalThis.getSelection?.() && !getActiveEditor())}
    }"#).unwrap();
    db.install_plugin(dir.path()).unwrap();
    db.set_plugin(name, true).unwrap();
    let token = run(&db, name, None).storage.token;
    let sessions = Sessions::default();
    let open = |s: &str| -> obobsang::Result<(i64, Preview)> {
        let id = db.create(1, draft(s))?;
        let work = db.prepare_editor_menu(
            name,
            &token,
            pick(id, None, 0, s),
            MenuScope::OpenMenuContent,
        )?;
        Ok((id, sessions.preview(&db, "main", work.run()?)?))
    };
    for case in ["rows", "listeners", "flood", "bind", "async", "x\u{202e}y"] {
        assert!(open(case).is_err(), "{case}");
    }
    let (id, pre) = open("abort").unwrap();
    assert!(pre.discarded_data);
    assert!(click(&sessions, &db, &pre.receipt.unwrap(), 0).is_err());
    assert_eq!(db.get(id).unwrap().revision, 1);
    let (id, pre) = open("ok").unwrap();
    let proposed = click(&sessions, &db, &pre.receipt.unwrap(), 0).unwrap();
    assert!(proposed.discarded_data);
    sessions
        .apply(&db, "main", id, &proposed.receipt.unwrap())
        .unwrap();
    assert_eq!(db.get(id).unwrap().body, "again");
    assert_eq!(db.plugins().unwrap()[0].storage.keys, 0);
}
