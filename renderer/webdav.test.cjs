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
const menu = (webdav, webdavPull, webdavRestore, webdavPublish)=>workspaceItems({
    entries:[], backup:true, export:true, webdav, webdavPull, webdavRestore, webdavPublish
}, ui);
const head = {id:"webdavLocal", command:"renderer_webdav_head"};
const pull = {id:"webdavPullLocal", command:"renderer_webdav_pull"};
const restore = {id:"webdavRestoreLocal", command:"renderer_webdav_restore"};
const publish = {id:"webdavPublishLocal", command:"renderer_webdav_publish"};
const operations = [head, pull, restore, publish];
const action = op=>menu(true, true, true, true).find(item=>item.id===op.id);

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
    if (op===publish) {
        assert.match(messages[start].text, /只读预览.*再次确认/);
        assert.match(messages.at(-1).text, /未启用自动同步/);
    } else {
        assert.match(messages.at(-1).text, /未执行同步/);
        if (op!==head) assert.match(messages.at(-1).text, /未导入笔记/);
    }
    return messages.at(-1);
}

(async()=>{
    for (const flag of [undefined, false, "true", 1]) {
        assert(!menu(flag, true).some(item=>item.id===head.id || item.id===pull.id));
        assert(!menu(true, flag).some(item=>item.id===pull.id));
        assert(!menu(true, true, flag).some(item=>item.id===restore.id));
        assert(!menu(true, true, true, flag).some(item=>item.id===publish.id));
    }
    assert.deepEqual(menu(true).map(item=>item.id).slice(-4),
        ["backupLocal", "exportLocal", head.id, "separator_1"]);
    assert.deepEqual(menu(true, true).map(item=>item.id).slice(-5),
        ["backupLocal", "exportLocal", head.id, pull.id, "separator_1"]);
    assert.deepEqual(menu(true, true, true).map(item=>item.id).slice(-6),
        ["backupLocal", "exportLocal", head.id, pull.id, restore.id, "separator_1"]);
    assert.deepEqual(menu(true, true, true, true).map(item=>item.id).slice(-7),
        ["backupLocal", "exportLocal", head.id, pull.id, restore.id, publish.id, "separator_1"]);
    assert.equal(action(publish).label, "首次发布 WebDAV 加密快照…");
    assert(menu(false, false, true).some(item=>item.id===restore.id));
    assert.equal(action(restore).label, "离线恢复加密快照…");
    assert.equal(action(head).label, "自托管 WebDAV…");
    assert.equal(action(pull).label, "下载 WebDAV 加密快照…");
    assert.equal(calls.length, 0);

    // All operations share the guard, even when the menu is reopened.
    for (const op of operations) {
        let finish;
        respond = ()=>new Promise(resolve=>{finish=resolve;});
        const before = calls.length;
        const start = messages.length;
        const first = action(op).click();
        const repeated = operations.map(other=>action(other).click());
        assert.deepEqual(calls.slice(before), [[op.command]]);
        assert.equal(messages.length, start + 1);
        assert.equal(hidden.length, before);
        finish(null);
        await Promise.all([first, ...repeated]);
        assert.equal(messages.length, start + 2);
        assert.match(messages.at(-1).text, op===publish ? /取消.*未写入远端.*未启用自动同步/ : /取消.*未执行同步/);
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
    const copy = {name:"obobsang-restored-" + "0123456789abcdef".repeat(2), files:1, bytes:0};
    const notDurable = "已生成明文副本，但无法确认目录已写入磁盘。请在目标目录核对。";
    for (const reply of [...failures, ()=>Promise.reject(notDurable + untrusted),
        ...[{name}, {name:"../"+copy.name}, {name:[copy.name]}, {other:untrusted},
            {files:0}, {files:100001}, {files:1.1}, {files:untrusted},
            {bytes:-1}, {bytes:68719476737}, {bytes:0.5}, {bytes:untrusted}]
            .map(fields=>()=>({...copy, ...fields}))]) {
        const failed = await run(restore, reply);
        assert.match(failed.text, /无法确认明文副本已恢复/);
        assert.equal(failed.type, "error");
        assert(!failed.text.includes(copy.name));
    }
    const warning = await run(restore, ()=>Promise.reject(notDurable));
    assert.match(warning.text, /已生成明文副本.*核对/);
    assert.equal(warning.type, "error");
    for (const result of [copy, {...copy, files:100000, bytes:68719476736}]) {
        const saved = await run(restore, ()=>result);
        assert.match(saved.text, /已离线恢复到独立明文目录/);
        assert(saved.text.includes(copy.name));
        assert(saved.text.includes(result.files + " 个文件"));
        assert(saved.text.includes(result.bytes.toLocaleString("zh-CN") + " 字节"));
    }

    const committed = {files:2, bytes:89, catalog_current:true, lease_released:true};
    const blocked = "远端已有主引用、索引目录或同步锁，不支持首次发布。";
    const conflict = await run(publish, ()=>Promise.reject(blocked));
    assert.match(conflict.text, /不支持首次发布.*只读核对/);
    assert.equal(conflict.type, "error");
    for (const reply of [...failures, ()=>Promise.reject(blocked+untrusted),
        ...[{files:0}, {files:100001}, {bytes:68719476737}, {bytes:-1},
            {catalog_current:1}, {lease_released:"true"}, {other:untrusted}]
            .map(fields=>()=>({...committed, ...fields}))]) {
        const failed = await run(publish, reply);
        assert.match(failed.text, /无法确认首次发布结果.*只读核对远端.*勿直接重试/);
        assert.doesNotMatch(failed.text, /主引用已切换|未写入远端|已首次发布/);
        assert.equal(failed.type, "error");
        assert.equal(failed.timeout, 0);
    }
    for (const [catalog_current, lease_released] of [[false,true], [true,false], [false,false]]) {
        const partial = await run(publish, ()=>({...committed, catalog_current, lease_released}));
        assert.match(partial.text, /主引用已切换.*只读核对远端.*勿直接重试/);
        assert.equal(partial.text.includes("索引目录待核对"), !catalog_current);
        assert.equal(partial.text.includes("未确认同步锁已释放"), !lease_released);
        assert.equal(partial.type, "error");
        assert.equal(partial.timeout, 0);
    }
    const success = await run(publish, ()=>committed);
    assert.match(success.text, /已首次发布所选 WebDAV 加密快照.*2 个文件.*89 字节/);
    assert.notEqual(success.type, "error");
    assert(!messages.some(message=>message.text.includes(untrusted)));
    assert.equal(edits, 0);
    console.log("WebDAV check, download, offline restore and first publication menus, native calls, cancellation, retries and safe results passed");
})().catch(error=>{console.error(error);process.exitCode=1;});
