import {updateFlow} from "./sync-update.js";
// Offline merge and explicit remote updates share the same three-way view.
const actions = {
    unchanged:"未变化", metadata:"时间变化", add:"新增", modify:"修改",
    remove:"删除", move:"移动", move_modify:"移动并修改"
};
const reasons = {
    "local-upsert-cloud-upsert":"两边的内容不同",
    "local-remove-cloud-upsert":"本地删除，远端已修改",
    "local-upsert-cloud-remove":"本地已修改，远端删除",
    "divergent-move":"路径或移动后的内容不同",
    "linked-path":"与其他文件的选择有关",
    "syncignore-remove":"忽略规则有变，需确认删除"
};
const sides = {base:"共同基线",local:"本地",cloud:"远端副本"};
const pageSize = 20;
function element(tag, text, className) {
    const node = document.createElement(tag);
    if (text != null) node.textContent = text;
    if (className) node.className = className;
    return node;
}

function fileSummary(entry, side) {
    const version = entry[side];
    const node = element("div", null, "mergeVersion");
    const delta = actions[entry[side + "_delta"]];
    node.append(element("strong", sides[side] + (delta ? " · " + delta : "")));
    if (!version) {
        node.append(element("span", "无文件"));
        return node;
    }
    if (entry.path !== version.path) node.append(element("bdi", version.path));
    const time = new Date(version.updated);
    node.append(element("span", version.size.toLocaleString() + " 字节"),
        element("span", Number.isNaN(time.getTime()) ? "未知时间" : time.toLocaleString()));
    const id = element("code", version.id.slice(0,10));
    id.title = version.id;
    node.append(id);
    return node;
}

function compareText(texts, entry) {
    const contents = element("div", null, "mergeColumns mergeText");
    const raw = side => texts[side] && (texts[side].title + "\n" + texts[side].body).split("\n");
    const baseline = raw("base");
    for (const key of Object.keys(sides)) {
        const cell = element("div");
        cell.append(element("strong", sides[key]));
        const lines = raw(key);
        if (!lines) {
            cell.append(element("p", entry[key] ? "无可预览的正文" : "无文件"));
        } else {
            const pre = element("pre");
            let start = 0, end = 0;
            // Highlight one contiguous range between common edge lines. This
            // is a reading aid, never a mechanical merge of the selected sides.
            if (key !== "base" && baseline) {
                const common = Math.min(lines.length,baseline.length);
                while (start < common && baseline[start] === lines[start]) ++start;
                while (end < common-start && baseline.at(-end-1) === lines.at(-end-1)) ++end;
            } else start = lines.length;
            pre.append(lines.slice(0,start).join("\n"));
            const middle = lines.slice(start,lines.length-end);
            if (middle.length) {
                if (start) pre.append("\n");
                pre.append(element("mark", middle.join("\n") || " "));
            }
            if (end) {
                if (start || middle.length) pre.append("\n");
                pre.append(lines.slice(-end).join("\n"));
            }
            cell.append(pre);
            if (texts[key].truncated) cell.append(element("p", "节选，部分内容未展示"));
        }
        contents.append(cell);
    }
    return contents;
}

export function openMerge(api, updates) {
    if (document.querySelector("#mergeDialog[open]")) return;
    const panel = element("dialog");
    panel.id = "mergeDialog";
    panel.setAttribute("aria-labelledby","mergeTitle");
    panel.innerHTML = '<div class="row"><h3 id="mergeTitle">合并加密快照</h3><button id="mergeClose">关闭</button></div>' +
        '<p class="mergeNote">只读取本机的三个仓库。请保留原始副本，确认基线是双方上次一致的版本。每项按整个文件处理，结果写入新的本地仓库。</p>' +
        '<form id="mergeSources" autocomplete="off">' +
        '<label>共同基线仓库<input id="mergeBase" required></label>' +
        '<label>本地修改后的仓库<input id="mergeLocal" required></label>' +
        '<label>刚下载的远端仓库<input id="mergeCloud" required></label>' +
        '<label>三份仓库共用的口令或密钥<input id="mergeKey" type="password" required></label>' +
        '<button id="mergeInspect" type="submit">核对快照和冲突</button></form>' +
        '<p id="mergeStatus" role="status"></p><p id="mergeError" role="alert"></p>' +
        '<section id="mergeReview" hidden>' +
        '<details id="mergeIds"><summary>来源与快照 ID</summary></details>' +
        '<p id="mergeLimits" class="mergeNote"></p>' +
        '<div class="row mergeFilter"><input type="search" id="mergeSearch" placeholder="按文件路径查找" aria-label="按文件路径查找">' +
        '<select id="mergeScope" aria-label="变更范围"><option value="conflict">全部冲突</option><option value="todo">待处理</option><option value="all">全部变更</option></select>' +
        '<button id="mergePrev">上一页</button><span id="mergeRange"></span><button id="mergeNext">下一页</button></div>' +
        '<div id="mergeRows"></div><p id="mergeProgress" role="status"></p>' +
        '<label><input type="checkbox" id="mergeTrust"> 我已核对共同基线、变更和删除项</label>' +
        '<div class="row"><button id="mergeBack">换一组仓库</button><button id="mergeApply">生成合并仓库</button></div>' +
        '</section><section id="mergeDone" hidden><label>新加密仓库<input id="mergeOutput" readonly></label>' +
        '<p>请单独恢复到新目录并核对内容。发布时使用下载远端副本时保留的版本号。</p><button id="mergeCopy">复制路径</button></section>';
    const el = id => panel.querySelector("#merge" + id);
    const sources = el("Sources"), review = el("Review"), rows = el("Rows");
    const scope = el("Scope"), search = el("Search"), trust = el("Trust");
    const status = el("Status"), error = el("Error"), output = el("Output");
    let plan, inputs, current = 0, busy = false;
    const selected = new Map();
    function clear() {
        inputs = plan = null;
        selected.clear();
        el("Key").value = "";
        rows.replaceChildren();
        review.hidden = true;
        el("Ids").querySelectorAll("p").forEach(row => row.remove());
        trust.checked = false;
        search.value = "";
        current = 0;
    }
    function lock(value) {
        busy = value;
        panel.setAttribute("aria-busy", String(value));
        sources.inert = review.inert = value;
        el("Close").disabled = value;
    }
    const flow = updates ? updateFlow(api, panel, updates) : null;
    const call = (kind, data) => flow && kind === "compare_merge" ? flow.compare(data) :
        api("transfer", {request:{kind,sources:inputs,...data}});
    const fail = err => { error.textContent = String(err.message || err); };
    function progress() {
        if (!plan) return;
        const remaining = plan.conflicts - selected.size;
        el("Progress").textContent = plan.changes.length + " 项变更 · " + plan.conflicts + " 项冲突 · " +
            (remaining ? remaining + " 项待选择" : "已完成核对");
        el("Apply").disabled = Boolean(remaining || !trust.checked);
    }
    function choose(entry,side) {
        selected.set(entry.path,side);
        trust.checked = false;
        error.textContent = "";
        if (scope.value === "todo") render();
        progress();
    }
    function row(entry, index) {
        const item = element("article");
        item.dataset.path = entry.path;
        const path = element("bdi", entry.path);
        path.className = "mergePath";
        item.append(path);
        const from = sides[entry.suggested];
        item.append(element("p", entry.conflict ?
            (reasons[entry.conflict] || "需要选择") + " · 建议" + from :
            "采用" + from + (entry[entry.suggested] ? "" : "的删除操作"), "mergeReason"));
        const cols = element("div",null,"mergeColumns");
        for (const side of Object.keys(sides)) {
            const summary = fileSummary(entry,side);
            if (side !== "base" && entry.conflict) {
                const label = element("label");
                const radio = element("input");
                radio.type = "radio";
                radio.value = side;
                radio.name = "mergeChoice" + index;
                radio.checked = selected.get(entry.path) === side;
                radio.onchange = () => { if (radio.checked) choose(entry,side); };
                label.append(radio, (entry[side] ? "保留" : "接受删除 · ") + sides[side]);
                summary.append(label);
            }
            cols.append(summary);
        }
        item.append(cols);
        if (entry.related.length) {
            const related = element("details");
            related.append(element("summary","相关文件 · " + entry.related.length));
            for (const relatedPath of entry.related) {
                const go = element("button", relatedPath);
                go.onclick = () => { scope.value="all"; search.value=relatedPath; resetView(); };
                related.append(go);
            }
            item.append(related);
        }
        if (Object.keys(sides).some(key => /\.(sy|md|markdown|txt)$/i.test(entry[key]?.path || ""))) {
            const show = element("button","对照正文");
            show.className = "mergeCompare";
            const detail = element("div");
            show.onclick = async () => {
                if (busy) return;
                if (detail.firstChild) {
                    detail.replaceChildren();
                    show.textContent = "对照正文";
                    return;
                }
                lock(true);
                error.textContent = "";
                show.textContent = "正在核对并解密…";
                try {
                    const texts = await call("compare_merge",{token:plan.token,path:entry.path});
                    detail.append(compareText(texts,entry));
                    show.textContent = "收起正文";
                } catch (err) {
                    fail(err);
                    show.textContent = "重试对照";
                } finally {
                    lock(false);
                }
            };
            item.append(show,detail);
        }
        return item;
    }
    function render() {
        const term = search.value.toLowerCase();
        const entries = plan.changes.filter(change =>
            (scope.value === "all" || (change.conflict && (scope.value !== "todo" || !selected.has(change.path)))) &&
            (!term || [change.path,change.local?.path,change.cloud?.path,change.base?.path]
                .some(path => path?.toLowerCase().includes(term))));
        const pages = Math.max(1,Math.ceil(entries.length/pageSize));
        current = Math.max(0,Math.min(current,pages-1));
        const start = current * pageSize;
        rows.replaceChildren(...entries.slice(start,start+pageSize).map(row));
        if (!entries.length) rows.append(element("p", "当前范围没有匹配的文件。"));
        rows.scrollTop = 0;
        el("Range").textContent = (current+1) + " / " + pages;
        el("Prev").disabled = !current;
        el("Next").disabled = current >= pages-1;
    }
    function resetView() {
        current = 0;
        render();
    }
    function display() {
        sources.hidden = true;
        review.hidden = false;
        scope.value = plan.conflicts ? "conflict" : "all";
        for (const key of Object.keys(sides)) {
            const label = element("p", sides[key] + " · " + inputs[key]);
            label.append(element("code",plan[key]));
            el("Ids").append(label);
        }
        el("Limits").textContent = (plan.unscanned ? plan.unscanned +
            " 个文件版本无法检查内部关联。" : "") +
            "请切换到全部变更检查新增和删除。对照只展示支持的正文，标色范围可能含未改动行。";
        render();
        progress();
        status.textContent = "";
    }
    for (const field of sources.querySelectorAll("input")) {
        field.spellcheck = false;
        field.autocomplete = "off";
        field.setAttribute("autocapitalize","off");
        field.setAttribute("autocorrect","off");
        field.maxLength = field.type === "password" ? 8192 : 4096;
        if (field.type !== "password") field.placeholder = "本机仓库绝对路径";
    }
    sources.onsubmit = async event => {
        event.preventDefault();
        if (busy || plan || sources.hidden) return;
        inputs = {base:el("Base").value,local:el("Local").value,cloud:el("Cloud").value,key:el("Key").value};
        el("Key").value = "";
        lock(true);
        error.textContent = "";
        status.textContent = "正在验证三份仓库和文件关联…";
        try {
            plan = await call("review_merge");
            display();
        } catch (err) {
            clear();
            sources.hidden = false;
            status.textContent = "";
            fail(err);
        } finally {
            lock(false);
            if (plan) search.focus();
            else el("Key").focus();
        }
    };
    el("Apply").onclick = async () => {
        if (busy || !plan || !trust.checked || selected.size !== plan.conflicts) return;
        lock(true);
        error.textContent = "";
        status.textContent = "正在重新验证三端并生成新仓库…";
        const choices = Array.from(selected,([path,side]) => ({path,side}));
        try {
            if (flow) {
                status.textContent = "正在验证选择并检查写回范围…";
                await flow.prepare(plan.token,choices);
                status.textContent = "";
                return;
            }
            const result = await call("apply_merge",{token:plan.token,choices});
            clear();
            el("Done").hidden = false;
            status.textContent = "合并成功 · " + result.files.toLocaleString() + " 个文件 · " +
                result.bytes.toLocaleString() + " 字节 · " + result.id;
            output.value = result.path;
            output.focus();
            output.select();
        } catch (err) {
            status.textContent = "";
            trust.checked = false;
            progress();
            fail(err);
        } finally {
            lock(false);
        }
    };
    el("Back").onclick = () => {
        if (busy) return;
        clear();
        sources.hidden = false;
        status.textContent = error.textContent = "";
        el("Key").focus();
    };
    el("Copy").onclick = async () => {
        output.focus();
        output.select();
        try {
            await navigator.clipboard.writeText(output.value);
            el("Copy").textContent = "已复制";
        } catch {
            el("Copy").textContent = "已选中，请手动复制";
        }
    };
    el("Prev").onclick = () => { --current; render(); };
    el("Next").onclick = () => { ++current; render(); };
    search.oninput = scope.onchange = resetView;
    trust.onchange = progress;
    el("Close").onclick = () => { if (!busy) panel.close(); };
    panel.oncancel = event => { if (busy) event.preventDefault(); };
    panel.onclose = () => { clear(); panel.remove(); flow?.close(); };
    document.body.append(panel);
    panel.showModal();
    if (flow) {
        plan = updates.review.merge;
        inputs = {base:"已核实的基线",local:"本机已保存的数据",cloud:updates.review.destination};
        display();
        search.focus();
    } else el("Base").focus();
}
