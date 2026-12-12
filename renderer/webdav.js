"use strict";
// The native dialogs own all connection details, key entry and file selection.
// Share one guard across both operations and across workspace menu rebuilds.
let busy = false;

function reportHead({has_latest, indexes, catalog_current}, showMessage) {
    if (typeof has_latest !== "boolean" || typeof catalog_current !== "boolean" ||
        (!has_latest && indexes !== 0) || (has_latest && catalog_current && indexes === 0)) {
        throw Error("Invalid WebDAV head");
    }
    if (!has_latest) {
        showMessage("未发现 WebDAV 快照，也可能是路径或权限问题。这不代表身份验证已通过。未执行同步。", 8000);
    } else if (!catalog_current) {
        showMessage("WebDAV 索引目录与最新快照引用不一致。未执行同步。", 8000, "error");
    } else {
        showMessage("WebDAV 索引目录共 " + indexes + " 条，包含最新快照引用。未执行同步。", 6000);
    }
}

function reportPull({name}, showMessage) {
    // Display only a generated basename, never a path. The remote index count
    // isn't a count of downloads: only the latest snapshot was copied.
    if (typeof name !== "string" || !/^obobsang-webdav-[0-9a-f]{32}$/.test(name)) {
        throw Error("Invalid WebDAV copy");
    }
    showMessage("最新快照已另存为独立加密副本：" + name +
        "。索引元数据可能为明文。未导入笔记，未执行同步。", 10000);
}

function pullFailure(error) {
    // Only distinguish known, fixed host outcomes; never echo diagnostics.
    if (error === "未发现可下载的最新快照，请检查目录和权限") {
        return "未发现可下载的最新快照，请检查目录和权限。";
    }
    if (error === "已下载加密副本，但无法确认目录已写入磁盘。请在目标目录核对。") {
        return "加密副本已下载，但无法确认已写入磁盘，请先核对目标目录。";
    }
    return "无法确认 WebDAV 下载成功，请检查连接设置并核对目标目录。";
}

async function run(pull, showMessage, hideMessage) {
    if (busy) return;
    busy = true;
    let progress;
    try {
        progress = showMessage(pull ? "正在下载 WebDAV 加密快照…" : "正在检查自托管 WebDAV 快照（只读）…", -1);
        const result = pull ? await window.__TAURI__.core.invoke("renderer_webdav_pull")
            : await window.__TAURI__.core.invoke("renderer_webdav_head");
        if (result === null) {
            showMessage(pull ? "已取消 WebDAV 下载，未导入笔记，未执行同步。" : "已取消 WebDAV 检查，未执行同步。", 3000);
            return;
        }
        if (!Number.isInteger(result.indexes) || result.indexes < 0 || result.indexes > 100000) {
            throw Error("Invalid WebDAV index count");
        }
        if (pull) reportPull(result, showMessage);
        else reportHead(result, showMessage);
    } catch (error) {
        showMessage(pull ? pullFailure(error) + "未导入笔记，未执行同步。" :
            "WebDAV 只读检查失败，请检查网络、服务地址、目录和凭据。未执行同步。", 8000, "error");
    } finally {
        busy = false;
        if (progress) hideMessage(progress);
    }
}

exports.checkWebDAV = (showMessage, hideMessage) => run(false, showMessage, hideMessage);
exports.pullWebDAV = (showMessage, hideMessage) => run(true, showMessage, hideMessage);
