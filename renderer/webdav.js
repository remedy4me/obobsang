"use strict";
// The native dialogs own all connection details, key entry and file selection.
// Share one guard across all operations and across workspace menu rebuilds.
let busy = false;

function validIndexes(count) {
    return Number.isInteger(count) && count >= 0 && count <= 100000;
}

function reportHead({has_latest, indexes, catalog_current}, showMessage) {
    if (!validIndexes(indexes) || typeof has_latest !== "boolean" || typeof catalog_current !== "boolean" ||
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

function reportPull({name, indexes}, showMessage) {
    // Display only a generated basename, never a path. The remote index count
    // isn't a count of downloads: only the latest snapshot was copied.
    if (!validIndexes(indexes) || typeof name !== "string" || !/^obobsang-webdav-[0-9a-f]{32}$/.test(name)) {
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

function validSize(files, bytes) {
    return Number.isInteger(files) && files >= 1 && files <= 100000 &&
        Number.isInteger(bytes) && bytes >= 0 && bytes <= 64 * 1024 ** 3;
}

function snapshotSize(files, bytes) {
    return "（" + files + " 个文件，" + bytes.toLocaleString("zh-CN") + " 字节）";
}

function reportRestore(result, showMessage) {
    const {name, files, bytes} = result;
    if (Object.keys(result).length !== 3 || typeof name !== "string" ||
        !/^obobsang-restored-[0-9a-f]{32}$/.test(name) || !validSize(files, bytes)) {
        throw Error("Invalid offline restore result");
    }
    showMessage("已离线恢复到独立明文目录：" + name + snapshotSize(files, bytes) +
        "。未导入笔记，未执行同步。", 10000);
}

function restoreFailure(error) {
    if (error === "已生成明文副本，但无法确认目录已写入磁盘。请在目标目录核对。") {
        return "已生成明文副本，但无法确认目录已写入磁盘。请在目标目录核对。";
    }
    return "无法确认明文副本已恢复，请检查仓库密钥、文件及目标目录。";
}

function reportPublish(result, showMessage) {
    const {files, bytes, catalog_current, lease_released} = result;
    if (Object.keys(result).length !== 4 || !validSize(files, bytes) ||
        typeof catalog_current !== "boolean" || typeof lease_released !== "boolean") {
        throw Error("Invalid WebDAV publication result");
    }
    // Once the remote head has moved, a catalog or lock problem is not a
    // rollback. Keep the warning visible until the user dismisses it.
    if (!catalog_current || !lease_released) {
        showMessage("远端主引用已切换到所选快照。" + (catalog_current ? "" : "索引目录待核对。") +
            (lease_released ? "" : "未确认同步锁已释放。") +
            "请先只读核对远端，勿直接重试。本次未启用自动同步。", 0, "error");
        return;
    }
    showMessage("已首次发布所选 WebDAV 加密快照" + snapshotSize(files, bytes) +
        "。本次未启用自动同步。", 10000);
}

function publishFailure(error) {
    if (error === "远端已有主引用、索引目录或同步锁，不支持首次发布。") {
        return "远端已有主引用、索引目录或同步锁，不支持首次发布。请先只读核对远端。本次未启用自动同步。";
    }
    // A lost response or malformed result cannot establish whether writes occurred.
    return "无法确认首次发布结果，请先只读核对远端，勿直接重试。本次未启用自动同步。";
}

function action({command, progress, cancelled, report, failure, failureTimeout = 8000}) {
    return async (showMessage, hideMessage) => {
        if (busy) return;
        busy = true;
        let message;
        try {
            message = showMessage(progress, -1);
            const result = await window.__TAURI__.core.invoke(command);
            if (result === null) {
                showMessage(cancelled, 3000);
                return;
            }
            report(result, showMessage);
        } catch (error) {
            showMessage(failure(error), failureTimeout, "error");
        } finally {
            busy = false;
            if (message) hideMessage(message);
        }
    };
}

exports.checkWebDAV = action({
    command:"renderer_webdav_head",
    progress:"正在检查自托管 WebDAV 快照（只读）…",
    cancelled:"已取消 WebDAV 检查，未执行同步。",
    report:reportHead,
    failure:()=>"WebDAV 只读检查失败，请检查网络、服务地址、目录和凭据。未执行同步。"
});

exports.pullWebDAV = action({
    command:"renderer_webdav_pull",
    progress:"正在下载 WebDAV 加密快照…",
    cancelled:"已取消 WebDAV 下载，未导入笔记，未执行同步。",
    report:reportPull,
    failure:error=>pullFailure(error) + "未导入笔记，未执行同步。"
});

exports.restoreWebDAV = action({
    command:"renderer_webdav_restore",
    progress:"正在离线恢复加密快照到独立明文目录…",
    cancelled:"已取消离线恢复，未导入笔记，未执行同步。",
    report:reportRestore,
    failure:error=>restoreFailure(error) + "未导入笔记，未执行同步。"
});

exports.publishWebDAV = action({
    command:"renderer_webdav_publish",
    progress:"首次发布：先只读预览，再次确认后才会写入 WebDAV。",
    cancelled:"已取消首次发布，未写入远端，未启用自动同步。",
    report:reportPublish,
    failure:publishFailure,
    failureTimeout:0
});
