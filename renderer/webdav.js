"use strict";
// The native dialog owns all connection details. Only the read-only result
// crosses the bridge. Keep this guard across workspace menu rebuilds.
let checking = false;

exports.checkWebDAV = async (showMessage, hideMessage) => {
    if (checking) return;
    checking = true;
    let progress;
    try {
        progress = showMessage("正在检查自托管 WebDAV 快照（只读）…", -1);
        const head = await window.__TAURI__.core.invoke("renderer_webdav_head");
        if (head === null) {
            showMessage("已取消 WebDAV 检查，未执行同步。", 3000);
            return;
        }
        const {has_latest, indexes, catalog_current} = head;
        if (typeof has_latest !== "boolean" || typeof catalog_current !== "boolean" ||
            !Number.isSafeInteger(indexes) || indexes < 0 || (!has_latest && indexes !== 0) ||
            (has_latest && catalog_current && indexes === 0)) {
            throw Error("Invalid WebDAV head");
        }
        if (!has_latest) {
            showMessage("未发现 WebDAV 快照，也可能是路径或权限问题。这不代表身份验证已通过。未执行同步。", 8000);
        } else if (!catalog_current) {
            showMessage("WebDAV 索引目录与最新快照引用不一致。未执行同步。", 8000, "error");
        } else {
            showMessage("WebDAV 索引目录共 " + indexes + " 条，包含最新快照引用。未执行同步。", 6000);
        }
    } catch {
        // Never surface native diagnostics or server-provided text.
        showMessage("WebDAV 只读检查失败，请检查网络、服务地址、目录和凭据。未执行同步。", 8000, "error");
    } finally {
        checking = false;
        if (progress) hideMessage(progress);
    }
};
