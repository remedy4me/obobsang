// The editor's transition queue holds the saved document identity until
// cancel or commit. Each mode gets its own server-side preview token.
export async function duplicateDocument(api, key, notebookDocument) {
    const panel = document.createElement("dialog");
    panel.id = "duplicateDialog";
    panel.setAttribute("aria-labelledby", "duplicateHeading");
    panel.innerHTML = `
        <h2 id="duplicateHeading">复制文档</h2>
        <div class="duplicateSource"><small></small><strong></strong></div>
        <label><input type="checkbox" id="duplicateTree"> 包含所有未回收的子文档</label>
        <p class="duplicateHint"></p>
        <p id="duplicateStatus" role="status" aria-live="polite"></p>
        <div class="duplicateButtons">
            <button type="button" id="duplicateCancel">取消</button>
            <button type="button" id="duplicateConfirm" disabled>复制并打开</button>
        </div>`;
    const find = selector => panel.querySelector(selector);
    const tree = find("input");
    const hint = find(".duplicateHint");
    const status = find("#duplicateStatus");
    const cancel = find("#duplicateCancel");
    const confirm = find("#duplicateConfirm");
    let generation = 0, prepared, busy = false, result;
    function failure(error) {
        prepared = null;
        confirm.disabled = true;
        status.classList.add("duplicateError");
        status.textContent = String(error) + " 请关闭后重新检查原文。";
    }
    async function preview() {
        const current = ++generation;
        const selection = {...key, tree:tree.checked};
        confirm.disabled = true;
        prepared = null;
        status.classList.remove("duplicateError");
        status.textContent = "正在核对文档范围…";
        hint.textContent = notebookDocument ? "笔记本文档仅可复制为普通文档。" :
            tree.checked ? "在同级创建副本。选中范围内的块引用将指向副本，外部引用保持不变。" :
                "在同级创建一篇副本。指向子文档的引用仍会打开原文。";
        try {
            const plan = await api("preview_duplicate", selection);
            if (generation !== current) return;
            find("small").textContent = plan.book;
            find("strong").textContent = plan.title || "未命名文档";
            status.textContent = "将复制 " + plan.count + " 篇文档。" +
                (plan.attachments ? "包含已引用的专属附件，最多 " + plan.attachments + " 项。" : "") +
                "笔记本和工作空间附件继续共用。";
            prepared = {...selection, token:plan.token};
            confirm.disabled = false;
        } catch (error) {
            if (generation === current) failure(error);
        }
    }
    cancel.onclick = () => { if (!busy) panel.close(); };
    panel.oncancel = e => { if (busy) e.preventDefault(); };
    tree.disabled = !!notebookDocument;
    tree.onchange = preview;
    confirm.onclick = async () => {
        if (!prepared || busy) return;
        busy = true;
        confirm.disabled = tree.disabled = cancel.disabled = true;
        status.textContent = "正在创建副本…";
        try {
            result = await api("duplicate", prepared);
            panel.close();
        } catch (error) {
            failure(error);
            busy = false;
            tree.disabled = !!notebookDocument;
            cancel.disabled = false;
        }
    };
    document.body.append(panel);
    try {
        const closed = new Promise(resolve => panel.onclose = resolve);
        panel.showModal();
        preview();
        await closed;
        return result;
    } finally {
        generation++;
        panel.remove();
    }
}
