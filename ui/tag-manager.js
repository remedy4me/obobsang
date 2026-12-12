function el(tag, id, text) {
    const node = document.createElement(tag);
    if (id) node.id = id;
    if (text != null) node.textContent = text;
    return node;
}

function button(id, text, action) {
    const node = el("button", id, text);
    node.type = "button";
    node.onclick = action;
    return node;
}

// Materialize missing ancestors so "项目/进行中" can be renamed together
// with its siblings even when "项目" itself has never been applied.
function hierarchy(rows) {
    const nodes = new Map();
    for (const row of rows) {
        let label = row.label;
        while (label && !nodes.has(label)) {
            nodes.set(label, {label, lower:label.toLowerCase(), places:[], children:[]});
            const slash = label.lastIndexOf("/");
            if (slash <= 0) break;
            label = label.slice(0, slash);
        }
        nodes.get(row.label)?.places.push(row);
    }
    const roots = [];
    for (const entry of nodes.values()) {
        const slash = entry.label.lastIndexOf("/");
        const parent = slash > 0 && nodes.get(entry.label.slice(0, slash));
        (parent ? parent.children : roots).push(entry);
    }
    // markers is sorted by full label. Traverse iteratively to keep each
    // ancestor next to its descendants without recursing on deep paths.
    const ordered = [], stack = roots.reverse();
    while (stack.length) {
        const entry = stack.pop();
        ordered.push(entry);
        for (let i = entry.children.length - 1; i >= 0; i--) {
            const child = entry.children[i];
            child.depth = (entry.depth || 0) + 1;
            stack.push(child);
        }
    }
    return {ordered, nodes};
}

function list(host, items, render, empty) {
    host.replaceChildren();
    host.scrollTop = 0;
    if (!items.length) {
        host.append(el("p", null, empty));
        return;
    }
    let count = 0;
    const more = button(null, "显示更多", append);
    function append() {
        more.remove();
        const next = items.slice(count, count + 80).map(render);
        host.append(...next);
        count += next.length;
        if (count < items.length) host.append(more);
        if (count > 80) next[0]?.focus();
    }
    append();
}

export async function openTagManager({api, book, scope, rows, refresh, jump}) {
    if (document.getElementById("tagManager")) return;
    const dialog = el("dialog", "tagManager");
    dialog.setAttribute("aria-labelledby", "tagHeading");
    const header = el("div", "tagHeader");
    const reload = button("tagReload", "刷新", () => run(async () => {
        await reloadRows(current);
        status.textContent = "标签已刷新";
    }));
    const undo = button("tagUndo", "撤销本批", () => run(revert));
    const close = button("tagClose", "关闭", () => { if (!busy) dialog.close(); });
    header.append(el("h3", "tagHeading", "标签管理"), undo, reload, close);
    const scopeLine = el("div", "tagScope", "范围 · " + scope);
    const editor = el("div", "tagBrowser");
    const left = el("div", "tagChooser");
    const filter = el("input", "tagFilter");
    filter.type = "search";
    filter.placeholder = "筛选标签或层级路径";
    filter.setAttribute("aria-label", filter.placeholder);
    const tree = el("div", "tagTree");
    const remove = button("tagRemovePreview", "", () => {
        if (selected.size) preview({kind:"remove",labels:[...selected]});
    });
    left.append(filter, tree, el("div", "tagRemoveHint", "仅移除勾选的标签，不包含未勾选的子标签。"), remove);
    const right = el("div", "tagDetail");
    const title = el("strong", "tagCurrent");
    const rename = el("form", "tagRename");
    const newName = el("input", "tagNewName");
    newName.placeholder = "新标签全名，用 / 分层";
    newName.setAttribute("aria-label", newName.placeholder);
    const renamePreview = button("tagRenamePreview", "预览重命名", renameCurrent);
    rename.append(newName, renamePreview);
    rename.onsubmit = event => { event.preventDefault(); renameCurrent(); };
    const locations = el("div", "tagLocations");
    const locationTitle = el("div", "tagLocationTitle");
    right.append(title, rename, el("div", "tagRenameHint", "重命名同时更新所有子标签，保留其下级路径。"), locationTitle, locations);
    editor.append(left, right);

    const impact = el("div", "tagImpact");
    const summary = el("strong", "tagImpactSummary");
    const detail = el("div", "tagImpactDetail");
    const notes = el("div", "tagImpactNotes");
    const actions = el("div", "tagActions");
    const back = button("tagBack", "返回修改", leavePreview);
    const confirm = button("tagConfirm", "", () => run(commit));
    actions.append(back, confirm);
    impact.append(summary, detail, notes, actions);
    const status = el("div", "tagStatus");
    status.setAttribute("role","status");
    const error = el("div", "tagError");
    error.setAttribute("role","alert");
    const undoHint = el("div", "tagUndoHint", "可撤销最近一批修改。关闭窗口或提交下一批后，此处将无法撤销本批。");
    dialog.append(header, scopeLine, editor, impact, status, error, undoHint);

    let {ordered, nodes} = hierarchy(rows);
    let current, pending, previous;
    let busy = false, stale = false, needsRefresh = false;
    const selected = new Set();

    function controls() {
        dialog.setAttribute("aria-busy", String(busy));
        impact.hidden = !pending;
        editor.hidden = !!pending;
        editor.inert = busy || stale;
        undo.hidden = undoHint.hidden = !previous;
        undo.disabled = busy || !!pending || !previous;
        reload.disabled = busy || !!pending;
        close.disabled = busy;
        back.disabled = confirm.disabled = busy || !pending;
        remove.textContent = "预览移除（" + selected.size + "）";
        remove.disabled = busy || stale || !selected.size;
        newName.disabled = renamePreview.disabled = busy || stale || !current;
    }

    async function run(task) {
        if (busy || !dialog.open) return;
        busy = true;
        error.textContent = status.textContent = "";
        controls();
        try { await task(); }
        catch (reason) { error.textContent = String(reason); }
        finally {
            busy = false;
            controls();
        }
    }

    function choose(label) {
        current = label;
        for (const row of tree.querySelectorAll(".tag-row")) {
            row.querySelector("button").setAttribute("aria-current", String(row.dataset.label === current));
        }
        const entry = nodes.get(label);
        title.textContent = entry ? "#" + label + "#" : "没有选中的标签";
        newName.value = label || "";
        const places = entry?.places || [];
        locationTitle.textContent = "标签位置 · " + places.length + " 处";
        list(locations, places, place => {
            const link = button(null, null, () => {
                if (busy || stale || pending || !dialog.open) return;
                dialog.close();
                return jump(place.note, place.block);
            });
            link.className = "tag-location";
            link.dataset.note = place.note;
            link.dataset.block = place.block;
            link.append(el("span", null, place.title || "无标题"), el("small", null, place.block));
            return link;
        }, entry ? "该层级没有直接标记，重命名会更新其下的标签。" : "请选择左侧标签。");
        controls();
    }

    function renderTree(preferred = current) {
        const query = filter.value.trim().toLowerCase();
        const visible = ordered.filter(entry => entry.lower.includes(query));
        list(tree, visible, entry => {
            const {label, places} = entry;
            const row = el("div");
            row.className = "tag-row";
            row.dataset.label = label;
            row.style.paddingInlineStart = Math.min(entry.depth || 0, 5) * 10 + "px";
            const check = el("input");
            check.type = "checkbox";
            check.disabled = !places.length;
            check.checked = selected.has(label);
            check.setAttribute("aria-label", "仅移除标签 " + label);
            check.onchange = () => {
                if (check.checked) selected.add(label);
                else selected.delete(label);
                controls();
            };
            const name = button(null, null, () => choose(label));
            name.title = label;
            name.setAttribute("aria-current", String(label === current));
            name.append(el("span", null, label), el("span", null, places.length || "层级"));
            row.append(check, name);
            return row;
        }, ordered.length ? "没有匹配的标签" : "当前范围暂无标签");
        choose(visible.some(entry => entry.label === preferred) ? preferred : visible[0]?.label);
    }

    function renameCurrent() {
        if (!current || stale || busy || pending) return;
        const name = newName.value.trim();
        if (name === current) {
            error.textContent = "请填写不同的新标签名。";
        } else if (/[#,\x00-\x1f\x7f-\x9f]/.test(name) || name.split("/").some(part => !part.trim())) {
            error.textContent = "每个层级都要有名称，不能包含井号、英文逗号或控制字符。";
        } else {
            preview({kind:"rename", old:current, new:name});
        }
    }

    function preview(change) {
        if (pending || stale) return;
        run(async () => {
            const result = await api("preview_tags", {book, change});
            if (!result.token || !result.total || !result.notes?.length) throw Error("未找到可更改的标签。");
            summary.textContent = "将影响 " + result.notes.length + " 篇文档，共 " + result.total + " 处标签";
            const renaming = change.kind === "rename";
            detail.textContent = renaming
                ? "将「" + change.old + "」重命名为「" + change.new + "」，包含全部子标签。"
                : "仅移除以下 " + change.labels.length + " 个标签，未勾选的子标签会保留。";
            if (!renaming) {
                for (const label of change.labels) detail.append(el("span", null, "#" + label + "#"));
            }
            list(notes, result.notes, note => {
                const row = el("div");
                row.className = "tag-impact-note";
                row.dataset.note = note.id;
                row.dataset.count = note.count;
                row.append(el("span", null, note.title || "无标题"), el("span", null, note.count + " 处"));
                return row;
            });
            confirm.textContent = renaming ? "确认重命名" : "确认移除";
            pending = {change, token:result.token};
        });
    }

    function leavePreview() {
        if (busy) return;
        pending = null;
        error.textContent = "";
        controls();
    }

    async function reloadRows(preferred, reset = false) {
        if (needsRefresh) {
            await refresh();
            needsRefresh = false;
        }
        const next = hierarchy(await api("markers", {book, tags:true}));
        ordered = next.ordered;
        nodes = next.nodes;
        if (reset) filter.value = "";
        for (const label of selected) if (!nodes.get(label)?.places.length) selected.delete(label);
        renderTree(preferred);
        stale = false;
    }

    // Never repeat a committed write if the subsequent UI refresh fails.
    // Keep the undo token, mark the old list stale and retry reads only.
    async function afterWrite(preferred) {
        needsRefresh = stale = true;
        selected.clear();
        try { await reloadRows(preferred, true); }
        catch (reason) { error.textContent = "列表未更新，请点「刷新」重试。" + String(reason); }
    }

    async function commit() {
        if (!pending) return;
        const {change, token} = pending;
        const result = await api("apply_tags", {book, change, token});
        pending = null;
        previous = {token:result.undo, label:change.old || current};
        status.textContent = "已更新 " + result.documents + " 篇文档，共 " + result.total + " 处标签。";
        await afterWrite(change.new || current);
    }

    async function revert() {
        if (!previous || pending) return;
        const documents = await api("undo_tags", {token:previous.token});
        const preferred = previous.label;
        previous = null;
        status.textContent = "已撤销本批修改，恢复 " + documents + " 篇文档。";
        await afterWrite(preferred);
    }

    filter.oninput = () => renderTree();
    dialog.oncancel = event => {
        if (busy || pending) event.preventDefault();
        if (!busy && pending) leavePreview();
    };
    dialog.onclose = () => dialog.remove();
    renderTree();
    document.body.append(dialog);
    dialog.showModal();
    filter.focus();
}
