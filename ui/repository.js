function element(tag, id, text) {
    const node = document.createElement(tag);
    if (id) node.id = id;
    if (text) node.textContent = text;
    return node;
}

function button(id, title) {
    const node = element("button", id, title);
    node.type = "button";
    return node;
}

function field(id, title, type = "text") {
    const label = element("label", null, title);
    const input = element("input", id);
    input.type = type;
    input.spellcheck = false;
    input.autocomplete = "off";
    input.setAttribute("autocapitalize", "off");
    input.setAttribute("autocorrect", "off");
    label.append(input);
    return {label, input};
}

export function openRepository(api, book, bookName) {
    if (document.querySelector("#repoDialog[open]")) return;
    const panel = element("dialog", "repoDialog");
    panel.setAttribute("aria-labelledby", "repoTitle");
    const header = element("div");
    header.className = "row";
    const close = button("repoClose", "关闭");
    header.append(element("h3", "repoTitle", "离线加密仓库"), close);
    const modes = element("div", "repoModes");
    const create = button("repoCreate", "创建加密快照");
    const restore = button("repoRestore", "恢复到新目录");
    modes.append(create, restore);

    const scope = element("p", "repoScope");
    const warning = element("p", "repoWarning",
        "快照索引未加密。应用不会保存口令或仓库密钥，请自行妥善保管。");
    const form = element("form");
    form.autocomplete = "off";
    form.noValidate = true;
    const path = field("repoPath", "可信的思源仓库目录绝对路径");
    const secret = field("repoSecret", "口令或原版仓库密钥", "password");
    const confirm = field("repoConfirm", "再次输入口令或密钥", "password");
    const submit = element("button", "repoSubmit");
    submit.type = "submit";
    const error = element("p", "repoError");
    error.setAttribute("role", "alert");
    const status = element("p", "repoStatus");
    status.setAttribute("role", "status");
    form.append(path.label, secret.label, confirm.label, error, submit);
    const result = element("div", "repoResult");
    const output = field("repoOutput", "输出目录");
    output.input.readOnly = true;
    const copy = button("repoCopy", "复制路径");
    const hint = element("p", "repoHint");
    result.append(output.label, copy, hint);
    panel.append(header, modes, scope, warning, form, status, result);

    let creating = false;
    let busy = false;
    function clearSecrets() {
        secret.input.value = "";
        confirm.input.value = "";
    }
    function resetResult() {
        result.hidden = true;
        output.input.value = "";
        status.textContent = "";
        error.textContent = "";
        copy.textContent = "复制路径";
    }
    function lock(active) {
        busy = active;
        panel.setAttribute("aria-busy", String(active));
        close.disabled = restore.disabled = active;
        create.disabled = active || !book;
        submit.disabled = secret.input.disabled = active;
        path.input.disabled = active || creating;
        confirm.input.disabled = active || !creating;
    }
    function choose(mode) {
        if (busy) return;
        creating = mode;
        clearSecrets();
        resetResult();
        create.setAttribute("aria-pressed", String(mode));
        restore.setAttribute("aria-pressed", String(!mode));
        secret.input.autocomplete = mode ? "new-password" : "off";
        confirm.input.autocomplete = "new-password";
        path.label.hidden = mode;
        confirm.label.hidden = !mode;
        submit.textContent = mode ? "创建新仓库" : "恢复明文副本";
        scope.textContent = mode
            ? "将「" + bookName + "」所在工作空间当前已保存的文档和资源导出到本机新仓库。独立笔记本仅导出所选本。快照不含回收站和编辑历史。"
            : (book ? "" : "创建快照请先选中一个笔记本。") +
              "仅恢复可信来源的仓库。将在本机应用数据目录生成独立的明文 data 副本，不会覆盖现有笔记或自动导入。";
        lock(false);
        (mode ? secret.input : path.input).focus();
    }
    function fail(text, input) {
        error.textContent = text;
        input.focus();
        input.select();
    }
    form.onsubmit = async event => {
        event.preventDefault();
        if (busy) return;
        resetResult();
        const dir = path.input.value;
        if (!creating && !/^(?:\/|[A-Za-z]:[\\/]|\\\\)/.test(dir)) {
            return fail("请输入仓库目录的绝对路径。", path.input);
        }
        if (!secret.input.value.trim()) return fail("请输入口令或仓库密钥。", secret.input);
        if (creating && secret.input.value !== confirm.input.value) {
            return fail("两次输入不一致，请重新确认。", confirm.input);
        }
        lock(true);
        status.textContent = creating ? "正在创建加密快照…" : "正在恢复明文副本…";
        try {
            const request = creating
                ? api("repo_create", {book, secret:secret.input.value})
                : api("repo_restore", {path:dir, secret:secret.input.value});
            clearSecrets();
            const data = await request;
            status.textContent = (creating ? "已创建" : "已恢复") + " · " +
                data.files.toLocaleString() + " 个文件 · " + data.bytes.toLocaleString() + " 字节";
            output.input.value = data.path;
            hint.textContent = "快照 ID " + data.id + "。" + (creating
                ? "请将整个仓库目录另存到安全位置。"
                : "可复制此路径，在「工作空间」中导入。请保护好明文副本。");
            result.hidden = false;
            output.input.focus();
            output.input.select();
        } catch (err) {
            status.textContent = "";
            error.textContent = String(err);
        } finally {
            clearSecrets();
            lock(false);
            if (result.hidden) secret.input.focus();
        }
    };
    copy.onclick = async () => {
        output.input.focus();
        output.input.select();
        try {
            await navigator.clipboard.writeText(output.input.value);
            copy.textContent = "已复制";
        } catch {
            copy.textContent = "已选中，请按 Ctrl / ⌘ + C";
        }
    };
    create.onclick = () => choose(true);
    restore.onclick = () => choose(false);
    close.onclick = () => { if (!busy) panel.close(); };
    panel.oncancel = event => { if (busy) event.preventDefault(); };
    panel.onclose = () => {
        clearSecrets();
        panel.remove();
    };
    document.body.append(panel);
    panel.showModal();
    choose(Boolean(book));
}
