use super::run;
use obobsang::{
    Draft, Store,
    plugin_runtime::editor::{Selection, Sessions},
};
use serde_json::json;
use std::{fs, path::Path};

const NAME: &str = "selection";
const CODE: &str = r#"
const {Plugin,insertContent,getActiveEditor,showMessage}=require("siyuan");
function check(v){if (!v) throw Error("Mismatch")}
module.exports=class extends Plugin {
  async onload(){
    check(!getActiveEditor());
    await this.saveData("ephemeral",true);
    this.addCommand({langKey:"quote",when:c=>c.focus==="editor",enabled:c=>{
      check(!getActiveEditor() && !getSelection() && c.range.toString()==="");
      check(insertContent({data:"denied"}).status==="no-editor");
      return !c.range.collapsed;
    },editorCallback:async(p,c)=>{
      check(c.focus==="editor" && c.source==="commandPanel" && c.protyle===p && p===getActiveEditor().protyle);
      check(!p.block && !p.element && !c.fileTree && !c.id && !c.range.startContainer);
      check(!document.body && !document.querySelector && !("fetch" in globalThis) && !("__TAURI__" in globalThis));
      check(document.getSelection()===getSelection() && p.model.editor===getActiveEditor());
      const s=window.getSelection();
      check(s.rangeCount===1 && s===getSelection() && s.getRangeAt(0)===c.range && p.toolbar.range===c.range);
      check(insertContent({data:"<b>x</b>",dataType:"html"}).status==="unsupported-content");
      check(insertContent({data:"x",editor:{}}).status==="no-editor");
      check(insertContent({data:"x",range:{}}).status==="invalid-range");
      check(insertContent({data:""}).status==="empty-content");
      check(!s.isCollapsed && !c.range.collapsed);
      const text=c.range.toString();
      await this.saveData("text",text);
      showMessage(text);
      check(insertContent({data:"["+text,range:c.range,editor:getActiveEditor()}).status==="inserted");
      check(s.isCollapsed && c.range.collapsed);
      getActiveEditor().insert("]&amp;");
    }});
    this.addCommand({langKey:"abort",editorCallback:()=>{insertContent({data:"x"});throw Error("boom")}});
    this.addCommand({langKey:"block",editorCallback:()=>getActiveEditor().insert("x",true)});
    this.addCommand({langKey:"markup",editorCallback:()=>getActiveEditor().insert("<b>danger</b>")});
    this.addCommand({langKey:"large",editorCallback:()=>insertContent({data:"x".repeat(65537)})});
    this.addCommand({langKey:"nothing",editorCallback:()=>showMessage("no change")});
    this.addCommand({langKey:"erase",editorCallback:(_,c)=>c.range.deleteContents()});
    this.addCommand({langKey:"marker",editorCallback:()=>{throw Error("wrong")},execute:c=>{check(c.range.collapsed);insertContent({data:"➕"})}});
    this.addCommand({langKey:"ordinary",callback:()=>{showMessage("ok")}});
  }
  onunload(){check(!getActiveEditor());}
}"#;
fn pick(id: i64, revision: i64, path: Option<Vec<usize>>, start: usize, text: &str) -> Selection {
    Selection {
        id,
        revision,
        path,
        start,
        end: start + text.encode_utf16().count(),
        text: text.into(),
    }
}
fn draft(body: &str) -> Draft {
    Draft {
        title: "private title".into(),
        body: body.into(),
    }
}
pub(super) fn verify() {
    let tmp = tempfile::tempdir().unwrap();
    let file = tmp.path().join("db.sqlite");
    let mut db = Store::open(&file).unwrap();
    let other = Store::open(&file).unwrap();
    fs::write(
        tmp.path().join("plugin.json"),
        json!({"name":NAME,"version":"1","displayName":{"default":"sample"}}).to_string(),
    )
    .unwrap();
    fs::write(tmp.path().join("index.js"), CODE).unwrap();
    db.install_plugin(tmp.path()).unwrap();
    db.set_plugin(NAME, true).unwrap();
    let list = run(&db, NAME, None);
    let token = &list.storage.token;
    assert!(list.commands[0].editor && !list.commands[0].generic);
    assert_eq!(list.storage.keys, 0);
    assert!(
        db.prepare_plugin(NAME, Some("quote".into()))
            .unwrap()
            .run()
            .is_err()
    );
    let sessions = Sessions::default();
    let body = "before\r\n😀<&\rafter";
    let id = db.create(1, draft(body)).unwrap();
    let choose = || pick(id, 1, None, 7, "😀<&");
    let preview = |name: &str, s: Selection| {
        let work = db.prepare_editor_command(NAME, token, name.into(), s)?;
        sessions.preview(&db, "main", work.run()?)
    };
    let result = preview("quote", choose()).unwrap();
    assert_eq!(result.messages, ["😀<&"]);
    assert_eq!(result.replacement.as_deref(), Some("[😀<&]&"));
    assert!(result.discarded_data);
    assert_eq!(db.get(id).unwrap().revision, 1);
    assert_eq!(db.plugins().unwrap()[0].storage.keys, 0);
    let rejected = result.receipt.unwrap();
    sessions.cancel("main", &rejected);
    assert!(sessions.apply(&db, "main", id, &rejected).is_err());
    let closed = preview("quote", choose()).unwrap().receipt.unwrap();
    sessions.close("main");
    assert!(sessions.apply(&db, "main", id, &closed).is_err());
    assert_eq!(db.get(id).unwrap().revision, 1);
    for bad in ["abort", "block", "markup", "large", "ordinary"] {
        assert!(preview(bad, choose()).is_err(), "{bad}");
    }
    assert!(preview("nothing", choose()).unwrap().receipt.is_none());
    assert!(preview("quote", pick(id, 1, None, 8, "a")).is_err());
    assert!(preview("quote", pick(id, 1, None, 7, "misleading")).is_err());
    let first = preview("quote", choose()).unwrap().receipt.unwrap();
    let second = preview("quote", choose()).unwrap().receipt.unwrap();
    assert!(sessions.apply(&db, "main", id, &first).is_err());
    assert!(sessions.apply(&db, "other", id, &second).is_err());
    assert_eq!(sessions.apply(&db, "main", id, &second).unwrap(), 2);
    assert!(sessions.apply(&db, "main", id, &second).is_err());
    assert_eq!(db.get(id).unwrap().body, "before\r\n[😀<&]&\rafter");
    assert_eq!(db.plugins().unwrap()[0].storage.keys, 0);
    assert_eq!(db.restore(id, 2, 1).unwrap(), 3);
    assert_eq!(db.get(id).unwrap().body, body);
    let pending = preview("marker", pick(id, 3, None, 0, ""))
        .unwrap()
        .receipt
        .unwrap();
    other.save(id, 3, draft("concurrent")).unwrap();
    assert!(sessions.apply(&db, "main", id, &pending).is_err());
    assert_eq!(db.get(id).unwrap().body, "concurrent");
    let src=json!({"Type":"NodeDocument","ID":"20261001000000-abcdefg","Spec":"2","Children":[
        {"Type":"NodeParagraph","ID":"20261001000000-text001","Children":[
            {"Type":"NodeTextMark","TextMarkType":"strong em","TextMarkTextContent":"&#65;😀&lt;&amp;Z","Properties":{"style":"color:red"}},
            {"Type":"NodeTextMark","TextMarkType":"tag","TextMarkTextContent":"secret"},
            {"Type":"NodeText","Data":"tail"}]},
        {"Type":"NodeParagraph","ID":"20261001000000-text002"}]}).to_string();
    let rich = db.import(1, vec![src.clone()]).unwrap()[0];
    let prepare = |name: &str, s: Selection| {
        let work = db.prepare_editor_command(NAME, token, name.into(), s)?;
        sessions.preview(&db, "main", work.run()?)
    };
    assert!(prepare("quote", pick(rich, 1, Some(vec![0, 1]), 0, "secret")).is_err());
    assert!(prepare("marker", pick(rich, 1, None, 0, "")).is_err());
    let replace = prepare("quote", pick(rich, 1, Some(vec![0, 0]), 1, "😀<&"))
        .unwrap()
        .receipt
        .unwrap();
    sessions.apply(&db, "main", rich, &replace).unwrap();
    let doc = db.document(rich, 2).unwrap();
    let leaf = &doc["Children"][0]["Children"][0];
    assert_eq!(leaf["TextMarkTextContent"], "&#65;[😀&lt;&amp;]&amp;Z");
    assert_eq!(leaf["TextMarkType"], "strong em");
    assert_eq!(leaf["Properties"]["style"], "color:red");
    let remove = prepare("erase", pick(rich, 2, Some(vec![0, 2]), 1, "ai"))
        .unwrap()
        .receipt
        .unwrap();
    sessions.apply(&db, "main", rich, &remove).unwrap();
    assert_eq!(
        db.document(rich, 3).unwrap()["Children"][0]["Children"][2]["Data"],
        "tl"
    );
    let insert = prepare("marker", pick(rich, 3, Some(vec![1]), 0, ""))
        .unwrap()
        .receipt
        .unwrap();
    sessions.apply(&db, "main", rich, &insert).unwrap();
    assert_eq!(
        db.document(rich, 4).unwrap()["Children"][1]["Children"][0]["Data"],
        "➕"
    );
    assert_eq!(db.original(rich).unwrap(), src);
    let stale = prepare("marker", pick(id, 4, None, 0, ""))
        .unwrap()
        .receipt
        .unwrap();
    other.set_plugin(NAME, false).unwrap();
    other.set_plugin(NAME, true).unwrap();
    assert!(sessions.apply(&db, "main", id, &stale).is_err());
    assert_eq!(db.get(id).unwrap().revision, 4);
    let demo = db
        .install_plugin(&Path::new(env!("CARGO_MANIFEST_DIR")).join("examples/editor-plugin"))
        .unwrap();
    db.set_plugin(&demo.name, true).unwrap();
    let demo = run(&db, &demo.name, None);
    assert_eq!(demo.commands[0].label, "给选区加引号");
    let work = db
        .prepare_editor_command(
            "obobsang-selection",
            &demo.storage.token,
            "quote".into(),
            pick(id, 4, None, 0, "con"),
        )
        .unwrap();
    let proposed = sessions.preview(&db, "main", work.run().unwrap()).unwrap();
    assert_eq!(proposed.replacement.as_deref(), Some("「con」"));
}
