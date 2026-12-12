function element(tag, text) {
    const node = document.createElement(tag);
    if (text) node.textContent = text;
    return node;
}

const labels = {
    update:"可更新", added:"新增", conflict:"冲突", local:"本地修改",
    missing:"源目录缺失", moved:"源位置变化", resource:"资源"
};

// Resolve new documents in parent-first order, regardless of scan order.
// Never let a missing, ineligible or circular dependency become selectable.
function prepare(data) {
    const rows = data.changes.map(change => ({
        ...change, selectable:change.selectable === true && !data.binding, children:[]
    }));
    const updates = rows.filter(row => row.kind === "update" && row.selectable);
    const conflicts = rows.filter(row => row.kind === "conflict" && row.selectable);
    const candidates = new Map(rows.filter(row => row.kind === "added" && row.selectable)
        .map(row => [row.path, row]));
    const additions = [];
    for (const row of candidates.values()) {
        row.selectable = false;
        if (row.parent == null) additions.push(row);
        else candidates.get(row.parent)?.children.push(row);
    }
    for (const row of additions) {
        row.selectable = true;
        for (const child of row.children) additions.push(child);
    }
    for (const row of candidates.values()) {
        if (!row.selectable) row.detail = "无法同时导入所需的父文档。";
    }
    const moves = rows.filter(row => row.kind === "moved" && row.selectable);
    const removals = rows.filter(row => row.kind === "missing" && row.selectable);
    return {rows, updates, additions, conflicts, candidates, moves, removals};
}

export function openLocalSync(api, book, onApplied) {
    if (document.getElementById("localSyncDialog")) return;
    const panel = element("dialog");
    panel.id = "localSyncDialog";
    panel.setAttribute("aria-labelledby", "localSyncTitle");
    panel.innerHTML = `
        <div class="row"><h3 id="localSyncTitle">从源目录更新副本</h3><button id="localSyncClose">关闭</button></div>
        <div id="localSyncReview">
            <p>核对同批导入的所有笔记本。仅修改本地副本，不写入源目录。默认选中可更新的文档，新增、冲突、移动和移入回收站都需要单独选择。</p>
            <form>
                <label>最初导入的工作空间、data 或笔记本目录
                    <input id="localSyncPath" required placeholder="请输入可信的本机绝对路径" autocomplete="off" spellcheck="false">
                </label>
                <button id="localSyncPreview" type="submit">预览变化</button>
            </form>
            <p id="localSyncStatus" role="status"></p>
            <p id="localSyncNotice" role="status"></p>
            <p id="localSyncError" role="alert"></p>
            <button id="localSyncRetryRefresh" hidden>仅重试刷新</button>
            <div id="localSyncChanges"></div>
            <p id="localSyncSummary" role="status"></p>
            <button id="localSyncApply" disabled>应用更新</button>
        </div>
        <div id="localSyncCompare" hidden>
            <div class="row"><h4>文档对比</h4><button id="localSyncCompareClose">返回预览</button></div>
            <p id="localSyncComparePath"></p>
            <p id="localSyncCompareNote"></p>
            <div class="sync-pair">
                <div><strong>本地副本</strong><h4 id="localSyncLocalTitle"></h4><pre id="localSyncLocalBody"></pre></div>
                <div><strong>源版本</strong><h4 id="localSyncSourceTitle"></h4><pre id="localSyncSourceBody"></pre></div>
            </div>
        </div>
        <div id="localSyncDecision" hidden>
            <h4>确认所选变化</h4>
            <p id="localSyncDecisionNote"></p>
            <ul id="localSyncReplacements"></ul>
            <p id="localSyncDecisionSummary"></p>
            <label><input type="checkbox" id="localSyncAcknowledge">我已核对上述文档，同意应用所列操作</label>
            <div class="row"><button id="localSyncBack">返回预览</button><button id="localSyncConfirm" disabled>确认并应用全部所选变化</button></div>
        </div>`;
    const $ = id => panel.querySelector("#localSync" + id);
    const path = $("Path"), scan = $("Preview"), close = $("Close"), apply = $("Apply");
    const list = $("Changes"), status = $("Status"), error = $("Error"), summary = $("Summary");
    const compare = $("Compare"), decision = $("Decision"), acknowledge = $("Acknowledge");
    const confirm = $("Confirm"), retry = $("RetryRefresh"), notice = $("Notice");
    let result, pending, opener, draft, committed, busy = false;

    function canConfirm() {
        return !busy && pending && acknowledge.checked && !$("Replacements").querySelector("input:not(:checked)");
    }
    function lock(value) {
        busy = value;
        panel.setAttribute("aria-busy", String(value));
        close.disabled = list.inert = retry.disabled = value;
        retry.hidden = !committed;
        path.disabled = scan.disabled = value || !!committed;
        $("Back").disabled = acknowledge.disabled = value;
        $("Replacements").inert = value;
        confirm.disabled = !canConfirm();
        if (value) apply.disabled = true;
        else refresh();
    }
    function view(target, trigger) {
        $("Review").hidden = close.hidden = !!target;
        compare.hidden = target !== compare;
        decision.hidden = target !== decision;
        if (target) {
            opener = trigger;
            (target === compare ? $("CompareClose") : $("Back")).focus();
        } else {
            pending = null;
            confirm.disabled = true;
            acknowledge.checked = false;
            $("Replacements").replaceChildren();
            for (const field of ["LocalBody", "LocalTitle", "SourceBody", "SourceTitle", "ComparePath", "CompareNote"]) {
                $(field).textContent = "";
            }
            opener?.focus();
            opener = null;
        }
    }
    function reset() {
        result = null;
        view(null);
        status.textContent = error.textContent = summary.textContent = notice.textContent = "";
        list.replaceChildren();
        apply.textContent = "应用更新";
        apply.disabled = true;
    }
    function invalidate() {
        // Retain only choices, never an old submission or its acknowledgement.
        if (result) {
            const chosen = rows => new Set(rows.filter(row => row.control.checked).map(row => row.path));
            draft = {
                source:result.source, token:result.token,
                updates:chosen(result.updates), additions:chosen(result.additions),
                conflicts:new Map(result.conflicts.map(row => [row.path, row.control.value]))
            };
        }
        reset();
    }
    function failed(reason) {
        invalidate();
        const message = String(reason);
        error.textContent = message.includes("重新预览") ? message : message + "。请核对目录并重新预览。";
    }
    function current() {
        if (busy || !result) return false;
        if (result.source === path.value) return true;
        failed("目录已更改");
        return false;
    }

    function refresh() {
        if (!result || busy) return;
        if (result.binding) {
            apply.textContent = "绑定已核对的目录";
            apply.disabled = false;
            return;
        }
        function count(rows, all) {
            const size = rows.reduce((n, row) => n + Number(row.control.checked), 0);
            if (all) {
                all.checked = size === rows.length;
                all.indeterminate = size > 0 && size < rows.length;
            }
            return size;
        }
        const updates = count(result.updates, $("AllUpdates"));
        const additions = count(result.additions, $("AllAdded"));
        const keep = result.conflicts.filter(row => row.control.value === "keep_local").length;
        const replace = result.conflicts.filter(row => row.control.value === "use_source").length;
        const moves = count(result.moves);
        const removals = count(result.removals);
        const total = updates + additions + keep + replace + moves + removals;
        summary.textContent = total ? `更新 ${updates} 篇 · 新增 ${additions} 篇 · 保留本地 ${keep} 篇 · 采用源版本 ${replace} 篇` : "";
        if (moves) summary.textContent += " · 移动 " + moves + " 项";
        if (removals) summary.textContent += " · 移入回收站 " + removals + " 篇";
        apply.disabled = total === 0;
        apply.textContent = total ? (replace || moves || removals ? "核对并应用" : "应用") + " " + total + " 项变化" : "暂无选中的变化";
    }
    function selectRow(row) {
        if (row.kind === "added") {
            if (row.control.checked) {
                let parent = result.candidates.get(row.parent);
                while (parent) {
                    parent.control.checked = true;
                    parent = result.candidates.get(parent.parent);
                }
            } else {
                const descendants = [...row.children];
                for (const child of descendants) {
                    child.control.checked = false;
                    for (const item of child.children) descendants.push(item);
                }
            }
        }
        refresh();
    }
    function selectAll(group, rows, added) {
        const label = element("label");
        const box = element("input");
        box.type = "checkbox";
        box.id = added ? "localSyncAllAdded" : "localSyncAllUpdates";
        box.onchange = () => {
            for (const row of rows) row.control.checked = box.checked;
            refresh();
        };
        label.append(box, added ? "全选可新增文档（选择子文档会同时选择所需父文档）" : "全选可更新文档");
        group.append(label);
    }
    function changeEntry(row) {
        const entry = element("div");
        entry.className = "sync-change";
        entry.dataset.kind = row.kind;
        entry.dataset.path = row.path;
        const detail = row.detail;
        const info = element("div");
        info.append(element("span", row.path), element("div", detail || (row.selectable ? "" : "不支持应用此变化。")));
        function compareButton() {
            const button = element("button", "对比");
            button.className = "sync-compare";
            button.onclick = () => inspect(row, button);
            return button;
        }
        if (row.selectable && row.kind === "conflict") {
            const select = element("select");
            select.setAttribute("aria-label", "处理冲突 " + row.path);
            select.append(new Option("跳过", "skip"), new Option("保留本地", "keep_local"), new Option("采用源版本", "use_source"));
            select.onchange = refresh;
            row.control = select;
            entry.append(info, compareButton(), select);
        } else if (row.selectable && ["update","added","moved","missing"].includes(row.kind)) {
            const label = element("label");
            const box = element("input");
            box.type = "checkbox";
            box.checked = row.kind === "update";
            if (row.kind === "missing") box.setAttribute("aria-label", "移入本地回收站 " + row.path);
            if (row.kind === "moved") box.setAttribute("aria-label", "按源目录移动 " + row.path);
            box.onchange = () => selectRow(row);
            row.control = box;
            label.append(box, info);
            entry.append(label);
            if (row.kind === "moved") entry.append(compareButton());
        } else {
            entry.append(info, element("small", "仅预览"));
        }
        return entry;
    }
    function display(data, source) {
        result = {...prepare(data), source, token:data.token, binding:data.binding};
        const {updates, additions, conflicts, rows} = result;
        status.textContent = `${data.unchanged} 篇未变化 · ${updates.length} 篇可更新 · ${additions.length} 篇可新增 · ${conflicts.length} 篇冲突可处理`;
        if (result.moves.length) status.textContent += " · " + result.moves.length + " 项可移动";
        if (result.removals.length) status.textContent += " · " + result.removals.length + " 篇可移入回收站";
        if (data.binding) status.textContent += "。旧版副本首次校验通过，可绑定此目录。";
        for (const [kind, title] of Object.entries(labels)) {
            const items = rows.filter(row => row.kind === kind);
            if (!items.length) continue;
            const group = element("details");
            group.open = ["update","added","conflict"].includes(kind) ||
                (["missing","moved"].includes(kind) && items.some(row => row.selectable));
            group.append(element("summary", title + " · " + items.length));
            if (kind === "update" && updates.length) selectAll(group, updates, false);
            if (kind === "added" && additions.length) selectAll(group, additions, true);
            if (kind === "conflict" && conflicts.length) {
                group.append(element("p", "保留本地只记录已查看当前源版本，源文档再次变化时仍会提示冲突。采用源版本需再次确认。"));
            }
            if (kind === "missing") group.append(element("p", "源文件缺失也可能是目录同步未完成。确认源端已删除后，再逐篇选择移入本地回收站。"));
            if (kind === "moved") group.append(element("p", "选择后按来源路径移动，保留文档 ID。若有子文档，会一起移动。"));
            if (kind === "resource") group.append(element("p", "本次只同步文档，不会替换或导入资源文件。"));
            for (const row of items) group.append(changeEntry(row));
            list.append(group);
        }
        if (draft?.source === source) {
            // A changed preview must not silently opt in new or excluded
            // paths, or resolve a conflict against new data.
            for (const row of updates) row.control.checked = draft.updates.has(row.path);
            for (const row of additions) {
                row.control.checked = draft.additions.has(row.path) &&
                    (row.parent == null || result.candidates.get(row.parent).control.checked);
            }
            if (draft.token === data.token) {
                for (const row of conflicts) row.control.value = draft.conflicts.get(row.path) ?? "skip";
            } else {
                notice.textContent = "源目录或本地数据已变化，请重新核对。仅保留仍可应用的更新和新增选择，冲突、移动与回收选择已重置为跳过。";
            }
        }
        draft = null;
    }

    panel.querySelector("form").onsubmit = async event => {
        event.preventDefault();
        if (busy || committed || $("Review").hidden) return;
        invalidate();
        lock(true);
        status.textContent = "正在核对文档与资源…";
        const source = path.value;
        try {
            const data = await api("preview_local_sync", {book, path:source});
            if (path.value === source) display(data, source);
            else failed("目录已更改");
        } catch (e) {
            failed(e);
        } finally {
            lock(false);
        }
    };
    async function inspect(row, button) {
        if (!current() || $("Review").hidden) return;
        lock(true);
        try {
            const data = await api("local_sync_compare", {book, path:result.source, token:result.token, document:row.path});
            $("ComparePath").textContent = row.path;
            $("CompareNote").textContent = data.truncated ? "内容过长，仅展示部分文字。采用源版本时将应用完整文档。" : "仅对比标题与正文文字。";
            for (const [prefix, value] of [["Local", data.local], ["Source", data.incoming]]) {
                $(prefix + "Title").textContent = value.title || "无标题";
                $(prefix + "Body").textContent = value.body;
            }
            view(compare, button);
        } catch (e) {
            failed(e);
        } finally {
            lock(false);
        }
    }
    // Once the transaction commits, a failing view refresh must never resend
    // the write or lose the IDs needed to reload the active note.
    async function refreshCommitted() {
        try {
            await onApplied(committed);
            committed = null;
            error.textContent = "";
        } catch (e) {
            error.textContent = "变化已保存，但界面刷新失败。重试只刷新笔记和列表，不会再次应用变化。" + String(e);
        }
    }
    retry.onclick = async () => {
        if (busy || !committed) return;
        lock(true);
        try {
            await refreshCommitted();
            if (!committed) status.textContent += "界面已刷新。";
        } finally {
            lock(false);
        }
    };
    async function submit(choices) {
        if (!current() || (!result.binding && !choices.length)) return;
        const {binding, source, token} = result;
        lock(true);
        status.textContent = "正在复核预览并更新本地副本…";
        if (!decision.hidden) $("DecisionSummary").textContent = status.textContent;
        try {
            const ids = await api("apply_sync_selection", {book, path:source, token, choices});
            // On a subsequent scan in this dialog, do not preselect previously
            // excluded documents or reuse actions that already committed.
            draft = {source, token, updates:new Set(), additions:new Set(), conflicts:new Map()};
            reset();
            status.textContent = binding ? "已绑定源目录。" : "已应用 " + choices.length + " 项变化。";
            if (ids.length) {
                committed = ids;
                await refreshCommitted();
            }
        } catch (e) {
            failed(e);
        } finally {
            lock(false);
        }
    }
    apply.onclick = () => {
        if (!current() || apply.disabled || $("Review").hidden) return;
        const choices = [];
        for (const row of [...result.updates, ...result.additions]) {
            if (row.control.checked) choices.push({path:row.path, action:row.kind === "added" ? "add" : "update"});
        }
        const replacements = [];
        for (const row of result.conflicts) {
            const action = row.control.value;
            if (action === "keep_local" || action === "use_source") choices.push({path:row.path, action});
            if (action === "use_source") replacements.push(row.path);
        }
        const moves = result.moves.filter(row => row.control.checked);
        const removals = result.removals.filter(row => row.control.checked);
        if (!replacements.length && !moves.length && !removals.length) return submit(choices);
        const messages = [];
        if (replacements.length) messages.push("采用源版本会替换冲突文档，原内容写入本地历史。");
        if (moves.length) messages.push("移动会同步所列文档层级，以及标明的源内容变化。");
        if (removals.length) messages.push("请逐篇确认移入本地回收站，可从回收站恢复。源目录保持不变。");
        $("DecisionNote").textContent = messages.join("");
        for (const row of moves) {
            choices.push({path:row.path, action:"move"});
            $("Replacements").append(element("li", "移动 · " + row.path + " · " + row.detail));
        }
        for (const row of removals) {
            choices.push({path:row.path, action:"recycle"});
            const item = element("li"), label = element("label"), consent = element("input");
            consent.type = "checkbox";
            consent.onchange = () => { confirm.disabled = !canConfirm(); };
            label.append(consent, "确认移入回收站 · " + row.path + " · " + row.detail);
            item.append(label);
            $("Replacements").append(item);
        }
        pending = choices;
        $("DecisionSummary").textContent = summary.textContent;
        for (const name of replacements) $("Replacements").append(element("li", "采用源版本 · " + name));
        view(decision, apply);
    };
    acknowledge.onchange = () => { confirm.disabled = !canConfirm(); };
    confirm.onclick = () => {
        if (canConfirm() && !decision.hidden) submit(pending);
    };
    $("Back").onclick = $("CompareClose").onclick = () => { if (!busy) view(null); };
    path.oninput = () => { if (!busy && !committed) invalidate(); };
    close.onclick = () => { if (!busy) panel.close(); };
    panel.oncancel = event => {
        if (busy || $("Review").hidden) event.preventDefault();
        if (!busy && $("Review").hidden) view(null);
    };
    panel.onclose = () => panel.remove();
    document.body.append(panel);
    panel.showModal();
    path.focus();
}
