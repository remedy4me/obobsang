"use strict";
// Original SiYuan MenuItem, input/confirmation dialogs and progress messages
// are supplied by the desktop renderer. Never request or display a source path.
const {checkWebDAV, pullWebDAV, restoreWebDAV, publishWebDAV} = require("./webdav.js");
const invoke = request => window.__TAURI__.core.invoke("renderer_workspace", {request});
let currentName = "", warned = false;
exports.workspaceName = () => currentName;

exports.workspaceList = async showMessage => {
    try {
        const list = await invoke({action:"list"});
        currentName = list.entries.find(item=>item.id===list.current)?.name || "";
        if (list.recovery && !warned) {
            warned = true;
            showMessage("上次选择的工作空间无法打开，已回到默认工作空间。原副本仍在列表中。", 0, "error");
        }
        return list;
    } catch {
        showMessage("暂时无法读取工作空间列表，请稍后重试。", 5000, "error");
        return null;
    }
};

exports.workspaceItems = (list, {openInputDialog, confirmDialog, showMessage, hideMessage, escapeHtml}) => {
    const lang = window.siyuan.languages;
    function failure(error) {
        showMessage(escapeHtml(String(error)), 6000, "error");
        return false;
    }
    function select(entry, message="") {
        if (entry.id === list.current) return;
        confirmDialog({
            title: lang.workspaceList,
            text: message + "切换到 <b>" + escapeHtml(entry.name) + "</b>？<br>" +
                (list.restart ? "保存当前编辑并重启应用。"
                    : "保存当前编辑并退出。请去掉 --import-workspace 参数后重新启动。"),
            confirm: async () => {
                try {
                    await invoke({action:"switch",id:entry.id});
                } catch (error) {
                    return failure(error);
                }
            }
        });
    }
    function add(importing) {
        let submitting = false;
        openInputDialog({
            title: importing ? "导入思源工作空间副本" : lang.createWorkspace,
            value: "",
            label: "工作空间名称",
            maxLength: 64,
            description: importing ? "下一步选择本地工作空间、data 或笔记本目录。文档和支持的资源将复制到独立配置，原目录保持不变。后续编辑不会写回原件。"
                : "在本机建立独立的空白工作空间，笔记和界面设置单独保存。",
            confirmText: importing ? "选择目录…" : lang.confirm,
            awaitConfirm: true,
            onConfirm: async (value, dialog) => {
                const name = value.trim();
                if (!name || submitting) return false;
                submitting = true;
                const progress = showMessage(importing ? "正在导入独立副本…" : "正在新建工作空间…", -1);
                try {
                    const created = await invoke({action:importing ? "import" : "create", name});
                    if (!created) return false;
                    if (!dialog.element.isConnected) {
                        showMessage("工作空间已加入列表，可以稍后切换。");
                        return false;
                    }
                    dialog.destroy();
                    select(created, importing ? "已导入 " + created.books + " 个笔记本、" + created.notes + " 篇文档。<br>" : "");
                    return false; // already dismissed before opening the confirmation
                } catch (error) {
                    return failure(error);
                } finally {
                    if (progress) hideMessage(progress);
                    submitting = false;
                }
            }
        });
    }
    const natural = new Intl.Collator(undefined, {numeric:true});
    const entries = list.entries.slice().sort((a,b) =>
        Number(b.id===list.current) - Number(a.id===list.current) || natural.compare(a.name, b.name));
    function output(exporting) {
        confirmDialog({
            title:exporting?"导出思源数据":"备份当前笔记库",
            text:exporting?"先保存当前编辑，再选择目录导出明文思源 data 副本。原笔记库不变；多个独立范围不能一次导出。":
                "先保存当前编辑，再选择目录生成 SQLite 备份。此备份不包含设置和未确认的编辑。",
            confirmLabel:"选择保存目录",
            confirm:async()=>{
                let progress;
                try {
                    const result=await window.obobsangWithSaved(async()=>{
                        progress=showMessage(exporting?"正在导出思源数据…":"正在备份笔记库…",-1);
                        return invoke({action:exporting?"export":"backup"});
                    });
                    if(result)showMessage((exporting?"已导出思源数据：":"已保存笔记库备份：")+escapeHtml(result.name));
                } catch(error) {
                    return failure(error instanceof Error?error.message:error);
                } finally {
                    if(progress)hideMessage(progress);
                }
            }
        });
    }
    return [
        {id:"newOrOpenBy", label:"导入思源工作空间副本…", icon:"iconFolder", click(){add(true);}},
        {id:"new", label:lang.createWorkspace, icon:"iconAdd", click(){add(false);}},
        ...(window.obobsangReview ? [{id:"reviewLocal", label:"未确认的编辑",icon:"iconHistory",
            click(){window.obobsangReview();}}] : []),
        ...(list.backup && window.obobsangWithSaved ? [{id:"backupLocal",label:"备份当前笔记库…",
            icon:"iconDownload",click(){output(false);}}] : []),
        ...(list.export && window.obobsangWithSaved ? [{id:"exportLocal",label:"导出思源数据…",
            icon:"iconUpload",click(){output(true);}}] : []),
        ...(list.webdav === true ? [{id:"webdavLocal",label:"自托管 WebDAV…",
            icon:"iconCloud",click(){return checkWebDAV(showMessage, hideMessage);}}] : []),
        ...(list.webdav === true && list.webdavPull === true ? [{id:"webdavPullLocal",label:"下载 WebDAV 加密快照…",
            icon:"iconDownload",click(){return pullWebDAV(showMessage, hideMessage);}}] : []),
        ...(list.webdavRestore === true ? [{id:"webdavRestoreLocal",label:"离线恢复加密快照…",
            icon:"iconRestore",click(){return restoreWebDAV(showMessage, hideMessage);}}] : []),
        ...(list.webdavPublish === true ? [{id:"webdavPublishLocal",label:"首次发布 WebDAV 加密快照…",
            icon:"iconUpload",click(){return publishWebDAV(showMessage, hideMessage);}}] : []),
        {id:"separator_1", type:"separator"},
        ...entries.map(item=>({
            label: '<div class="fn__ellipsis" style="max-width:256px">' + escapeHtml(item.name) + '</div>',
            current:item.id===list.current,
            icon:"iconFolder",
            click(){select(item);}
        }))
    ];
};
