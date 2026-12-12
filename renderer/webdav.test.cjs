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
const menu = (webdav, webdavPull)=>workspaceItems({entries:[], backup:true, export:true, webdav, webdavPull}, ui);
const head = {id:"webdavLocal", command:"renderer_webdav_head"};
const pull = {id:"webdavPullLocal", command:"renderer_webdav_pull"};
const action = op=>menu(true, true).find(item=>item.id===op.id);

async function run(op, reply) {
    const before = calls.length;
    const start = messages.length;
    respond = reply;
    await action(op).click();
    assert.deepEqual(calls.slice(before), [[op.command]]);
    assert.equal(messages.length, start + 2);
    assert.equal(messages[start].timeout, -1);
    assert.equal(hidden.length, before + 1);
    assert.equal(hidden.at(-1), start + 1);
    assert.match(messages.at(-1).text, /未执行同步/);
    if (op===pull) assert.match(messages.at(-1).text, /未导入笔记/);
    return messages.at(-1);
}

(async()=>{
    for (const flag of [undefined, false, "true", 1]) {
        assert(!menu(flag, true).some(item=>item.id===head.id || item.id===pull.id));
        assert(!menu(true, flag).some(item=>item.id===pull.id));
    }
    assert.deepEqual(menu(true).map(item=>item.id).slice(-4),
        ["backupLocal", "exportLocal", head.id, "separator_1"]);
    assert.deepEqual(menu(true, true).map(item=>item.id).slice(-5),
        ["backupLocal", "exportLocal", head.id, pull.id, "separator_1"]);
    assert.equal(action(head).label, "自托管 WebDAV…");
    assert.equal(action(pull).label, "下载 WebDAV 加密快照…");
    assert.equal(calls.length, 0);

    // Both operations share the guard, even when the menu is reopened.
    for (const op of [head, pull]) {
        let finish;
        respond = ()=>new Promise(resolve=>{finish=resolve;});
        const before = calls.length;
        const start = messages.length;
        const first = action(op).click();
        const second = action(head).click();
        const third = action(pull).click();
        assert.deepEqual(calls.slice(before), [[op.command]]);
        assert.equal(messages.length, start + 1);
        assert.equal(hidden.length, before);
        finish(null);
        await Promise.all([first, second, third]);
        assert.equal(messages.length, start + 2);
        assert.match(messages.at(-1).text, /取消.*未执行同步/);
        assert.equal(hidden.at(-1), start + 1);
    }

    const untrusted = "<b>never-display-this</b>";
    const failures = [()=>Promise.reject(untrusted), ()=>{throw Error(untrusted);}, ()=>undefined, ()=>({})];
    for (const reply of [...failures, ()=>({has_latest:true, indexes:untrusted, catalog_current:true}),
        ()=>({has_latest:true, indexes:-1, catalog_current:false}),
        ()=>({has_latest:false, indexes:2, catalog_current:false}),
        ()=>({has_latest:true, indexes:0, catalog_current:true})]) {
        const failed = await run(head, reply);
        assert.match(failed.text, /检查失败/);
        assert.equal(failed.type, "error");
    }
    const empty = await run(head, ()=>({has_latest:false, indexes:0, catalog_current:false}));
    assert.match(empty.text, /未发现.*快照.*路径或权限.*这不代表身份验证已通过/);
    const stale = await run(head, ()=>({has_latest:true, indexes:0, catalog_current:false}));
    assert.match(stale.text, /不一致/);
    const current = await run(head, ()=>({has_latest:true, indexes:12, catalog_current:true, other:untrusted}));
    assert.match(current.text, /共 12 条.*包含最新快照引用/);

    const name = "obobsang-webdav-" + "0123456789abcdef".repeat(2);
    for (const reply of [...failures, ()=>({name:"../"+name, indexes:1}), ()=>({name:[name], indexes:1}),
        ()=>({name:name+untrusted, indexes:1}), ()=>({name, indexes:100001}), ()=>({name, indexes:1.2}),
        ()=>Promise.reject("未发现可下载的最新快照，请检查目录和权限"+untrusted)]) {
        const failed = await run(pull, reply);
        assert.match(failed.text, /无法确认 WebDAV 下载成功/);
        assert.equal(failed.type, "error");
    }
    const missing = await run(pull, ()=>Promise.reject("未发现可下载的最新快照，请检查目录和权限"));
    assert.match(missing.text, /未发现可下载的最新快照/);
    const uncertain = await run(pull, ()=>Promise.reject("已下载加密副本，但无法确认目录已写入磁盘。请在目标目录核对。"));
    assert.match(uncertain.text, /无法确认已写入磁盘.*核对目标目录/);
    for (const indexes of [0, 72831]) {
        const saved = await run(pull, ()=>({name, indexes, other:untrusted}));
        assert.match(saved.text, /最新快照.*独立加密副本.*元数据可能为明文/);
        assert(saved.text.includes(name));
        assert(!saved.text.includes("72831"));
    }
    assert(!messages.some(message=>message.text.includes(untrusted)));
    assert.equal(edits, 0);
    console.log("WebDAV check and encrypted download menus, native calls, cancellation, retries and safe results passed");
})().catch(error=>{console.error(error);process.exitCode=1;});
