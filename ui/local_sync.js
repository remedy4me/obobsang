function element(tag, id, text) {
    const node = document.createElement(tag);
    if (id) node.id = id;
    if (text) node.textContent = text;
    return node;
}

const labels = {
    update:"可更新", local:"本地修改", conflict:"冲突", added:"新增", missing:"缺失",
    moved:"移动", resource:"资源"
};

export function openLocalSync(api, book, onApplied) {
    if (document.getElementById("localSyncDialog")) return;
    const panel = element("dialog", "localSyncDialog");
    panel.setAttribute("aria-labelledby", "localSyncTitle");
    const header = element("div");
    header.className = "row";
    const close = element("button", "localSyncClose", "关闭");
    header.append(element("h3", "localSyncTitle", "从源目录更新副本"), close);
    const form = element("form");
    const label = element("label", null, "最初导入的工作空间、data 或笔记本目录");
    const path = element("input", "localSyncPath");
    path.required = true;
    path.placeholder = "请输入可信的本机绝对路径";
    path.autocomplete = "off";
    path.spellcheck = false;
    label.append(path);
    const scan = element("button", "localSyncPreview", "预览变化");
    scan.type = "submit";
    form.append(label, scan);
    const status = element("p", "localSyncStatus");
    status.setAttribute("role", "status");
    const error = element("p", "localSyncError");
    error.setAttribute("role", "alert");
    const list = element("div", "localSyncChanges");
    const apply = element("button", "localSyncApply", "应用更新");
    panel.append(header, element("p", null,
        "检查同批导入的全部笔记本。只更新本地未编辑的原有文档，保留历史和最初快照。新增、缺失、移动、冲突文档和资源均跳过。不会写入源目录。"),
        form, status, error, list, apply);
    let result = null;
    let busy = false;
    function lock(value) {
        busy = value;
        panel.setAttribute("aria-busy", String(value));
        close.disabled = path.disabled = scan.disabled = value;
        apply.disabled = value || !(result?.ready || result?.binding);
    }
    function reset() {
        result = null;
        status.textContent = error.textContent = "";
        list.replaceChildren();
        apply.textContent = "应用更新";
        apply.disabled = true;
    }
    function display(data) {
        status.textContent = data.unchanged + " 篇未变化 · " + data.ready + " 篇可更新 · " +
            (data.changes.length - data.ready) + " 项跳过";
        for (const [kind, title] of Object.entries(labels)) {
            const rows = data.changes.filter(row => row.kind === kind);
            if (!rows.length) continue;
            const group = element("details");
            group.open = kind === "update" || kind === "conflict";
            group.append(element("summary", null, title + " · " + rows.length));
            for (const row of rows) {
                const entry = element("div");
                entry.append(element("span", null, row.path), element("span", null,
                    kind === "moved" ? "→ " + row.detail : row.detail));
                group.append(entry);
            }
            list.append(group);
        }
        if (data.binding) {
            status.textContent += "。旧版副本首次校验通过，可绑定此目录。";
            apply.textContent = "绑定已核对的目录";
        } else {
            apply.textContent = data.ready ? "更新 " + data.ready + " 篇副本" : "暂无可应用的更新";
        }
    }
    form.onsubmit = async event => {
        event.preventDefault();
        if (busy) return;
        reset();
        lock(true);
        status.textContent = "正在核对文档与资源…";
        try {
            result = await api("preview_local_sync", {book, path:path.value});
            display(result);
        } catch (e) {
            reset();
            error.textContent = String(e);
        } finally {
            lock(false);
        }
    };
    apply.onclick = async () => {
        if (busy || !result || !(result.binding || result.ready)) return;
        lock(true);
        status.textContent = "正在复核预览并更新本地副本…";
        const binding = result.binding;
        try {
            const ids = await api("apply_local_sync", {book, path:path.value, token:result.token});
            reset();
            status.textContent = binding ? "已绑定源目录。" : "已更新 " + ids.length + " 篇本地副本。";
            if (ids.length) await onApplied(ids);
        } catch (e) {
            if (result) reset();
            error.textContent = String(e);
        } finally {
            lock(false);
        }
    };
    reset();
    path.oninput = reset;
    close.onclick = () => panel.close();
    panel.oncancel = event => { if (busy) event.preventDefault(); };
    panel.onclose = () => panel.remove();
    document.body.append(panel);
    panel.showModal();
    path.focus();
}
