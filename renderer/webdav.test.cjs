"use strict";
const assert = require("node:assert/strict");
const {workspaceItems} = require("./workspace.js");

const calls = [], messages = [], hidden = [];
let respond, edits = 0;
global.window = {
    siyuan:{languages:{createWorkspace:"新建工作空间"}},
    obobsangWithSaved(){ edits++; },
    __TAURI__:{core:{invoke(...args){
        calls.push(args);
        return respond();
    }}}
};
const ui = {
    showMessage:(text, timeout, type)=>messages.push({text, timeout, type}),
    hideMessage:id=>hidden.push(id),
    openInputDialog(){ edits++; },
    confirmDialog(){ edits++; }
};
const menu = webdav=>workspaceItems({entries:[], backup:true, export:true, webdav}, ui);
const action = ()=>menu(true).find(item=>item.id==="webdavLocal");

async function run(reply) {
    const before = calls.length;
    const start = messages.length;
    respond = reply;
    await action().click();
    assert.deepEqual(calls.slice(before), [["renderer_webdav_head"]]);
    assert.equal(messages.length, start + 2);
    assert.equal(messages[start].timeout, -1);
    assert.equal(hidden.length, before + 1);
    assert.equal(hidden.at(-1), start + 1);
    assert.match(messages.at(-1).text, /未执行同步/);
    return messages.at(-1);
}

(async()=>{
    for (const flag of [undefined, false, "true", 1]) {
        assert(!menu(flag).some(item=>item.id==="webdavLocal"));
    }
    assert.deepEqual(menu(true).map(item=>item.id).slice(-4),
        ["backupLocal", "exportLocal", "webdavLocal", "separator_1"]);
    assert.equal(action().label, "自托管 WebDAV…");
    assert.equal(calls.length, 0);

    // A second click from a freshly opened menu must not open a second dialog.
    let finish;
    respond = ()=>new Promise(resolve=>{finish=resolve;});
    const first = action().click();
    const duplicate = action().click();
    assert.deepEqual(calls, [["renderer_webdav_head"]]);
    assert.equal(messages.length, 1);
    assert.equal(hidden.length, 0);
    finish(null);
    await Promise.all([first, duplicate]);
    assert.match(messages.at(-1).text, /取消.*未执行同步/);
    assert.deepEqual(hidden, [1]);

    const untrusted = "<b>never-display-this</b>";
    for (const reply of [()=>Promise.reject(untrusted), ()=>{throw Error(untrusted);},
        ()=>undefined, ()=>({}), ()=>({has_latest:true, indexes:untrusted, catalog_current:true}),
        ()=>({has_latest:true, indexes:-1, catalog_current:false}),
        ()=>({has_latest:false, indexes:2, catalog_current:false}),
        ()=>({has_latest:true, indexes:0, catalog_current:true})]) {
        const failed = await run(reply);
        assert.match(failed.text, /检查失败/);
        assert.equal(failed.type, "error");
    }
    const empty = await run(()=>({has_latest:false, indexes:0, catalog_current:false}));
    assert.match(empty.text, /未发现.*快照.*路径或权限.*这不代表身份验证已通过/);
    const stale = await run(()=>({has_latest:true, indexes:0, catalog_current:false}));
    assert.match(stale.text, /不一致/);
    const current = await run(()=>({has_latest:true, indexes:12, catalog_current:true, other:untrusted}));
    assert.match(current.text, /共 12 条.*包含最新快照引用/);
    assert(!messages.some(message=>message.text.includes(untrusted)));
    assert.equal(edits, 0);
    console.log("Read-only WebDAV menu, single native call, cancellation, retries and safe results passed");
})().catch(error=>{console.error(error);process.exitCode=1;});
