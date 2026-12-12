import {openAutomaticBackup} from "./automatic-backup.js";
import {openTransfer} from "./transfers.js";
import {openMerge} from "./snapshot-merge.js";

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

export function openRepository(api, book, bookName, updates) {
    if (document.querySelector("#repoDialog[open]")) return;
    const panel = element("dialog", "repoDialog");
    panel.setAttribute("aria-labelledby", "repoTitle");
    const header = element("div");
    header.className = "row";
    const close = button("repoClose", "关闭");
    header.append(element("h3", "repoTitle", "加密仓库"), close);
    const modes = element("div", "repoModes");
    const create = button("repoCreate", "创建加密快照");
    const restore = button("repoRestore", "恢复到新目录");
    const dav = button("repoWebdav", "WebDAV");
    const s3 = button("repoS3", "S3");
    const automatic = button("repoAutomatic", "自动备份");
    const pull = button("repoUpdates", "检查远端更新");
    const pair = button("repoPair","双向自动同步");
    pair.hidden = true;
    pull.hidden = automatic.hidden = true;
    const notebook = button("repoNotebook", "笔记本转换");
    const merge = button("repoMerge", "合并快照");
    const editor = button("repoEncryptedEditor", "临时编辑加密本");
    editor.title = "在独立窗口解锁思源加密笔记本，编辑后另存为新加密副本";
    editor.hidden = true;
    merge.hidden = notebook.hidden = s3.hidden = dav.hidden = true;
    modes.append(create, restore, dav, s3, merge, automatic, pull, pair, notebook, editor);
    api("transfer", {request:{kind:"supported"}}).then(support => {
        s3.hidden = dav.hidden = false;
        notebook.hidden = !support.notebooks;
        merge.hidden = !support.merge;
        editor.hidden = !support.encrypted_editor;
        pull.hidden = !support.automatic || !updates;
        automatic.hidden = !support.automatic;
        pair.hidden = !support.automatic || !updates?.pair;
        editor.onclick = async () => {
            if (busy || !panel.open) return;
            clearSecrets();
            resetResult();
            lock(true);
            status.textContent = "正在打开独立编辑器…";
            try {
                await api("transfer", {request:{kind:"encrypted_editor"}});
                panel.close();
            } catch {
                status.textContent = "无法启动独立编辑器，请检查图形环境。";
            } finally {
                lock(false);
            }
        };
        for (const item of [dav, s3, notebook, merge, automatic, pull, pair]) item.onclick = () => {
            if (busy || !panel.open) return;
            clearSecrets();
            panel.close();
            if (item === pull) openAutomaticBackup(api, book, bookName, updates);
            else if (item === pair) updates.pair(book,bookName);
            else if (item === automatic) openAutomaticBackup(api, book, bookName);
            else if (item === merge) openMerge(api);
            else openTransfer(api, item === notebook, support.downloads, item === s3);
        };
    }).catch(() => {});

    const scope = element("p", "repoScope");
    const warning = element("p", "repoWarning",
        "快照索引未加密。应用不会保存口令或仓库密钥，请自行妥善保管。");
    const form = element("form");
    form.autocomplete = "off";
    form.noValidate = true;
    const path = field("repoPath", "可信的思源仓库目录绝对路径");
    const previous = field("repoPrevious", "保留旧仓库的历史快照", "checkbox");
    previous.label.id = "repoPreviousLabel";
    previous.label.prepend(previous.input);
    const historyHelp = element("p", "repoHistoryHelp",
        "使用旧仓库的口令或密钥，将旧快照和本次快照一起保存到独立新仓库。原仓库保持不变。");
    const list = button("repoList", "读取历史快照");
    const picker = element("label", "repoPicker", "要恢复的快照");
    const snapshots = element("select", "repoSnapshot");
    const details = element("p", "repoDetails");
    picker.append(snapshots);
    const secret = field("repoSecret", "口令或原版仓库密钥", "password");
    const confirm = field("repoConfirm", "再次输入口令或密钥", "password");
    const submit = element("button", "repoSubmit");
    submit.type = "submit";
    const error = element("p", "repoError");
    error.setAttribute("role", "alert");
    const status = element("p", "repoStatus");
    status.setAttribute("role", "status");
    form.append(previous.label, historyHelp, path.label, picker, details, secret.label, confirm.label,
        list, error, submit);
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
    let listedPath;
    function resetHistory() {
        listedPath = null;
        snapshots.replaceChildren(new Option("自动选择最新快照", ""));
        picker.hidden = true;
        details.textContent = "";
    }
    function renderHistory(dir, rows) {
        resetHistory();
        listedPath = dir;
        for (const row of rows) {
            const label = (row.latest ? "最新 · " : "") +
                new Date(row.created).toLocaleString("zh-CN") + " · " + row.id.slice(0,10);
            const option = new Option(label, row.id);
            option.dataset.latest = String(row.latest);
            option.dataset.detail = row.files.toLocaleString() + " 个文件 · " +
                row.bytes.toLocaleString() + " 字节 · " + row.id + (row.memo ? " · " + row.memo : "");
            snapshots.append(option);
        }
        picker.hidden = !rows.length;
        status.textContent = rows.length
            ? "已读取 " + rows.length + " 个快照。请选定快照并重新输入口令或密钥。"
            : "该仓库没有可恢复的快照。";
    }
    snapshots.onchange = () => {
        resetResult();
        details.textContent = snapshots.selectedOptions[0]?.dataset.detail || "";
        submit.textContent = snapshots.value ? "恢复所选快照的明文副本" : "恢复最新明文副本";
    };
    path.input.oninput = () => {
        resetResult();
        resetHistory();
        if (!creating) submit.textContent = "恢复最新明文副本";
    };
    function lock(active) {
        busy = active;
        panel.setAttribute("aria-busy", String(active));
        pull.disabled = automatic.disabled = editor.disabled = merge.disabled = s3.disabled = dav.disabled = notebook.disabled = close.disabled = restore.disabled = active;
        create.disabled = active || !book;
        submit.disabled = secret.input.disabled = active;
        previous.input.disabled = active || !creating;
        path.input.disabled = active || (creating && !previous.input.checked);
        list.disabled = snapshots.disabled = active || creating;
        confirm.input.disabled = active || !creating;
    }
    function choose(mode) {
        if (busy) return;
        if (creating !== mode) path.input.value = "";
        creating = mode;
        resetHistory();
        previous.input.checked = false;
        previous.label.hidden = !creating;
        historyHelp.hidden = true;
        list.hidden = creating;
        clearSecrets();
        resetResult();
        create.setAttribute("aria-pressed", String(mode));
        restore.setAttribute("aria-pressed", String(!mode));
        secret.input.autocomplete = mode ? "new-password" : "off";
        confirm.input.autocomplete = "new-password";
        path.label.hidden = mode;
        confirm.label.hidden = !mode;
        submit.textContent = mode ? "创建新仓库" : "恢复最新明文副本";
        scope.textContent = mode
            ? "将「" + bookName + "」所在工作空间当前已保存的文档和资源导出到本机新仓库。独立笔记本仅导出所选本。快照不含回收站和编辑历史。"
            : (book ? "" : "创建快照请先选中一个笔记本。") +
              "仅恢复可信来源的仓库。将在本机应用数据目录生成独立的明文 data 副本，不会覆盖现有笔记或自动导入。";
        lock(false);
        (mode ? secret.input : path.input).focus();
    }
    previous.input.onchange = () => {
        clearSecrets();
        resetResult();
        historyHelp.hidden = path.label.hidden = !previous.input.checked;
        lock(false);
        (previous.input.checked ? path.input : secret.input).focus();
    };
    function fail(text, input) {
        error.textContent = text;
        input.focus();
        input.select();
    }
    async function run(listing) {
        if (busy || (creating && listing)) return;
        resetResult();
        const dir = path.input.value;
        if ((!creating || previous.input.checked) && !/^(?:\/|[A-Za-z]:[\\/]|\\\\)/.test(dir)) {
            return fail("请输入仓库目录的绝对路径。", path.input);
        }
        if (!secret.input.value.trim()) return fail("请输入口令或仓库密钥。", secret.input);
        if (creating && secret.input.value !== confirm.input.value) {
            return fail("两次输入不一致，请重新确认。", confirm.input);
        }
        if (!creating && snapshots.value && listedPath !== dir) {
            resetHistory();
            return fail("仓库路径已改变，请重新读取快照。", path.input);
        }
        lock(true);
        status.textContent = listing ? "正在读取快照…" : creating ? "正在创建加密快照…" : "正在恢复明文副本…";
        try {
            const request = listing
                ? api("repo_list", {path:dir, secret:secret.input.value})
                : creating
                    ? api("repo_create", {book, previous:previous.input.checked ? dir : null, secret:secret.input.value})
                    : api("repo_restore", {path:dir, id:snapshots.value || null, secret:secret.input.value});
            clearSecrets();
            const data = await request;
            if (listing) {
                renderHistory(dir, data);
                submit.textContent = "恢复最新明文副本";
                return;
            }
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
            if (listing && !error.textContent && !picker.hidden) snapshots.focus();
            else if (result.hidden) secret.input.focus();
        }
    }
    list.onclick = () => run(true);
    form.onsubmit = event => {
        event.preventDefault();
        return run(false);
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
