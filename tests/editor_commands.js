// Standalone contract checks for the bundled host and our synthetic example.
// Never feed external plugin code into this Node test. The desktop uses the
// bounded QuickJS child instead of Node or a WebView.
const assert = require("node:assert/strict");
const fs = require("node:fs");
const path = require("node:path");
const vm = require("node:vm");
const read = name => fs.readFileSync(path.resolve(__dirname,"..",name),"utf8");
const host = read("src/plugin_host.js");
const code = read("examples/editor-plugin/index.js");
const options = JSON.stringify({name:"example",i18n:JSON.parse(read("examples/editor-plugin/i18n/zh_CN.json"))});
async function run(selected,selection,source=code) {
    const ctx=vm.createContext(Object.create(null));
    const invoke=vm.runInContext(host,ctx);
    const settingsHost=vm.runInContext(read("src/plugin_settings.js"),ctx);
    const panelHost=vm.runInContext(read("src/plugin_panel.js"),ctx);
    const eventHost=vm.runInContext(read("src/plugin_events.js"),ctx);
    return JSON.parse(await invoke(source,options,selected,"{}",selection,{settingsHost,panelHost,eventHost}));
}
(async()=>{
    const list=await run(null,null);
    assert.equal(list.commands.length,3);
    assert(list.commands.every(c=>c.editor && !c.generic));
    assert.equal(list.replacement,null);
    await assert.rejects(run("caps",null));
    assert.equal((await run("caps","café")).replacement,"CAFÉ");
    assert.equal((await run("quote","🌱 & <")).replacement,"「🌱 & <」");
    assert.equal((await run("marker","")).replacement,"【待核对】");
    assert.equal((await run("marker","some text")).replacement,null);
    const synthetic=`
      const {Plugin,showMessage,getActiveEditor,insertContent}=require("siyuan");
      module.exports=class extends Plugin {
        onload(){
          showMessage(typeof getActiveEditor());
          this.addCommand({langKey:"both",callback:()=>showMessage("plain"),editorCallback:(p,ctx)=>{
            showMessage(ctx.focus);
            showMessage(document.getSelection().toString());
            showMessage(Object.keys(document).join("/"));
            showMessage(typeof p.element);
            showMessage(insertContent({data:"<span>no</span>",dataType:"html"}).status);
            p.model.editor.insert("a &amp; b");
            showMessage(getSelection().isCollapsed);
          }})
        }
        onunload(){showMessage(typeof getActiveEditor())}
      }`;
    const ordinary=await run("both",null,synthetic);
    assert.deepEqual(ordinary.messages,["undefined","plain","undefined"]);
    const editor=await run("both","selection",synthetic);
    assert.deepEqual(editor.messages,["undefined","editor","selection","getSelection","undefined",
        "unsupported-content","true","undefined"]);
    assert.equal(editor.replacement,"a & b");
    console.log("Editor command SDK fixtures passed");
})().catch(error=>{console.error(error);process.exitCode=1;});
