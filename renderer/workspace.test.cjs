// Run with the pinned renderer checkout after prepare.cjs, or pass app/ explicitly.
"use strict";
const assert = require("node:assert/strict");
const {createRequire} = require("node:module");
const fs = require("node:fs");
const {join, resolve} = require("node:path");
const app = resolve(process.argv[2] || join(require("./prepare.cjs").checkout,"app"));
const from = createRequire(join(app,"package.json"));
const {parse} = from("ifdef-loader/preprocessor");
const {transformSync} = createRequire(from.resolve("esbuild-loader"))("esbuild");
const patch = require("./workspace.cjs");
const {workspaceList, workspaceName, workspaceItems} = require("./workspace.js");

for (const file of ["menus/mainMenu.ts","boot/onGetConfig.ts","util/processTitle.ts"]) {
    const source = fs.readFileSync(join(app,"src",file),"utf8");
    const transformed = patch(file,source);
    const emitted = transformSync(parse(transformed,{BROWSER:true,MOBILE:false}),{loader:"ts",format:"cjs",target:"es6"}).code;
    assert.doesNotMatch(emitted,/require\("electron"\)|removeWorkspaceDir|showOpenDialog|setWorkspaceDir|getMobileWorkspaces/);
    if (file==="menus/mainMenu.ts") {
        assert.match(emitted,/id: "workspaceList"/);
        assert.match(emitted,/workspaceItems/);
    }
}
const current = "profile";
const list = {current,restart:true,entries:[
    {id:"ten",name:"本10"}, {id:"two",name:"本2"}, {id:current,name:"我的笔记"}
]};
const requests = [], messages = [], hidden = [];
let input, confirm, cancel = true, cancelExport = false;
global.window = {
    siyuan:{languages:{createWorkspace:"新建工作空间", workspaceList:"工作空间", confirm:"确定"}},
    __TAURI__:{core:{invoke:async (cmd,{request})=>{
        assert.equal(cmd,"renderer_workspace");
        requests.push(request);
        if (request.action==="list") return list;
        if (request.action==="import" && cancel) return null;
        if (request.action==="switch") return null;
        if (request.action==="backup") return {name:"notes-backup-test.sqlite"};
        if (request.action==="export") return cancelExport ? null : {name:"obobsang-export-test"};
        return {id:"new", name:request.name, books:1, notes:4};
    }}}
};
const ui = {
    openInputDialog:opts=>input=opts, confirmDialog:opts=>confirm=opts,
    showMessage:text=>messages.push(text), hideMessage:id=>hidden.push(id), escapeHtml:text=>text.replaceAll("<","&lt;")
};
(async()=>{
    const data = await workspaceList(ui.showMessage);
    assert.equal(workspaceName(),"我的笔记");
    const items = workspaceItems(data, ui);
    assert(items[3].current);
    assert.match(items[4].label,/本2/);
    items[3].click();
    assert.equal(confirm,undefined);
    items[0].click();
    assert.match(input.description,/不会写回/);
    const dialog = {element:{isConnected:true},destroy(){this.element.isConnected=false;}};
    await input.onConfirm("副本",dialog);
    assert(dialog.element.isConnected);
    assert.equal(confirm,undefined);
    cancel = false;
    await input.onConfirm("副本",dialog);
    assert(!dialog.element.isConnected);
    assert.match(confirm.text,/4 篇文档/);
    await confirm.confirm();
    assert.deepEqual(requests,[{action:"list"},{action:"import",name:"副本"},{action:"import",name:"副本"},{action:"switch",id:"new"}]);
    list.restart=false;
    items[4].click();
    assert.match(confirm.text,/--import-workspace/);
    items[1].click();
    assert.equal(input.title,"新建工作空间");
    await input.onConfirm(" 空本 ",dialog);
    assert.deepEqual(requests.at(-1),{action:"create",name:"空本"});
    let flushed=false;
    window.obobsangWithSaved=async operation=>{flushed=true;return operation();};
    assert(!workspaceItems(data,ui).some(item=>item.id==="backupLocal"));
    workspaceItems({...data,backup:true},ui).find(item=>item.id==="backupLocal").click();
    assert.match(confirm.text,/不包含设置/);
    await confirm.confirm();
    assert(flushed);
    assert.deepEqual(requests.at(-1),{action:"backup"});
    assert.match(messages.at(-1),/notes-backup-test\.sqlite/);
    flushed=false;
    workspaceItems({...data,export:true},ui).find(item=>item.id==="exportLocal").click();
    assert.match(confirm.text,/明文思源 data/);
    await confirm.confirm();
    assert(flushed);
    assert.deepEqual(requests.at(-1),{action:"export"});
    assert.match(messages.at(-1),/obobsang-export-test/);
    assert.equal(messages[hidden.at(-1)-1],"正在导出思源数据…");
    cancelExport=true;
    await confirm.confirm();
    assert.equal(messages.at(-1),"正在导出思源数据…");
    assert.equal(hidden.at(-1),messages.length);
    console.log("Workspace menu, guarded import, cancellation, creation and switch passed");
})().catch(error=>{console.error(error);process.exitCode=1;});
