const pageSize = 50;
const maxSelected = 10000;
const label = item => item.label || "未命名 · " + item.id;

function validItems(rows, limit) {
    return Array.isArray(rows) && rows.length <= limit &&
        rows.every(row => typeof row?.id === "string" && row.id && typeof row.label === "string") &&
        new Set(rows.map(row => row.id)).size === rows.length;
}

export function relationButton(column, cell, ready, load, save) {
    const button = document.createElement("button");
    button.className = "av-relation";
    button.dataset.field = column.id;
    button.textContent = cell.text || "添加关联";
    button.title = (column.name || "关联") + " · " + button.textContent;
    button.setAttribute("aria-haspopup","dialog");
    button.onclick = () => {
        if (ready() && !document.getElementById("avRelationDialog")) edit(column.name,load,save);
    };
    return button;
}

function edit(name, load, save) {
    const panel = document.createElement("dialog");
    panel.id = "avRelationDialog";
    panel.setAttribute("aria-labelledby","avRelationTitle");
    panel.innerHTML = `<h3 id="avRelationTitle"></h3>
        <p id="avRelationNotice"></p>
        <div class="av-relation-body">
          <div>
            <div class="row"><strong id="avRelationCount">已关联</strong>
              <button id="avRelationClear">清空</button></div>
            <div id="avRelationSelected" class="av-relation-list" aria-label="已关联记录"></div>
            <div class="row" id="avRelationSelectedPager" hidden>
              <button id="avRelationSelectedPrev">上一页</button>
              <span id="avRelationSelectedPage"></span>
              <button id="avRelationSelectedNext">下一页</button></div>
          </div>
          <div>
            <input id="avRelationSearch" type="search" placeholder="搜索候选记录" aria-label="搜索候选记录">
            <div id="avRelationCandidates" class="av-relation-list" aria-label="候选记录"></div>
            <div class="row"><button id="avRelationPrev">上一页</button>
              <span id="avRelationPage" role="status"></span>
              <button id="avRelationNext">下一页</button></div>
          </div>
        </div>
        <p>搜索只筛选候选记录。保存后立即更新关联及顺序，不会删除记录。</p>
        <div class="row"><span id="avRelationError" role="alert"></span>
          <button id="avRelationRetry" hidden>重新加载</button></div>
        <div class="row"><button id="avRelationReset">重置</button>
          <button id="avRelationCancel">取消</button>
          <button id="avRelationSave">保存关联</button></div>`;
    const $ = suffix => panel.querySelector("#avRelation" + suffix);
    const selected = $("Selected"), candidates = $("Candidates"), search = $("Search"), error = $("Error");
    $("Title").textContent = "编辑关联 · " + (name || "未命名字段");
    let revision, original = [], items = [], result, offset = 0;
    let request = 0, timer, locked = false;
    const dirty = () => items.length !== original.length || items.some((item,i) => item.id !== original[i].id);
    function controls() {
        const modified = dirty();
        $("Reset").disabled = locked || !modified;
        $("Clear").disabled = locked || !items.length;
        $("Save").disabled = locked || !modified || !result;
        $("Prev").disabled = !result || result.page <= 1;
        $("Next").disabled = !result?.has_more;
    }
    function drawCandidates() {
        if (!result) return;
        const ids = new Set(items.map(item => item.id));
        candidates.replaceChildren();
        if (!result.items.length) candidates.textContent = "没有匹配的候选记录";
        for (const item of result.items) {
            const added = ids.has(item.id);
            const button = document.createElement("button");
            button.className = "av-relation-add";
            button.dataset.id = item.id;
            button.textContent = (added ? "已关联 · " : "＋ ") + label(item);
            button.title = item.id;
            button.disabled = added;
            button.onclick = () => {
                if (!result?.items.includes(item) || items.some(row => row.id === item.id)) return;
                if (items.length >= maxSelected) {
                    error.textContent = "最多可关联 10000 条记录。";
                    return;
                }
                items.push(item);
                redraw(items.length-1);
            };
            candidates.append(button);
        }
    }
    function drawSelected(focus) {
        $("Count").textContent = "已关联 " + items.length + " 条";
        selected.replaceChildren();
        if (!items.length && revision !== undefined) selected.textContent = "暂未关联记录";
        $("SelectedPager").hidden = items.length <= pageSize;
        $("SelectedPrev").disabled = offset === 0;
        $("SelectedNext").disabled = offset + pageSize >= items.length;
        $("SelectedPage").textContent = (offset/pageSize+1) + " / " + Math.ceil(items.length/pageSize);
        items.slice(offset,offset+pageSize).forEach((item,i) => {
            const index = offset+i;
            const row = document.createElement("div");
            row.className = "av-relation-selected";
            row.dataset.id = item.id;
            const text = document.createElement("span");
            text.textContent = label(item);
            text.title = item.id;
            row.append(text);
            function action(key, title, delta) {
                const button = document.createElement("button");
                button.className = "av-relation-" + key;
                button.textContent = title;
                button.setAttribute("aria-label",title + " " + label(item));
                const target = index + delta;
                button.disabled = locked || target < 0 || target >= items.length;
                button.onclick = () => {
                    if (locked || button.disabled || items[index] !== item) return;
                    items.splice(index,1);
                    if (delta) items.splice(target,0,item);
                    redraw(Math.min(target,items.length-1));
                };
                row.append(button);
            }
            action("up","上移",-1);
            action("down","下移",1);
            action("remove","移除",0);
            selected.append(row);
            if (index === focus) row.scrollIntoView({block:"nearest"});
        });
    }
    function redraw(focus) {
        if (result) error.textContent = "";
        offset = Math.floor(Math.max(0,focus)/pageSize)*pageSize;
        controls();
        drawSelected(focus);
        drawCandidates();
    }
    $("SelectedPrev").onclick = () => redraw(offset-pageSize);
    $("SelectedNext").onclick = () => redraw(offset+pageSize);
    $("Clear").onclick = () => { items = []; redraw(0); };
    $("Reset").onclick = () => { items = original.slice(); redraw(0); };

    // Invalidate the previous response immediately, even while debouncing.
    // Only the first accepted page may initialize the selection and revision.
    function query(page, delay = 0) {
        if (panel.inert || locked || !panel.open) return;
        const ticket = ++request;
        clearTimeout(timer);
        result = null;
        controls();
        panel.setAttribute("aria-busy","true");
        candidates.replaceChildren();
        candidates.scrollTop = 0;
        $("Retry").hidden = true;
        $("Page").textContent = "加载中…";
        error.textContent = "";
        const keyword = search.value.trim();
        timer = setTimeout(async () => {
            try {
                if (new TextEncoder().encode(keyword).length > 4096) throw Error("搜索内容最多 4096 字节。");
                const data = await load({keyword,page});
                if (ticket !== request || !panel.open) return;
                if (revision !== undefined && revision !== data.target_revision) {
                    search.disabled = locked = true;
                    drawSelected();
                    throw Error("目标数据库已变化，请取消后重新打开关联编辑器。");
                }
                if (!Number.isSafeInteger(data.target_revision) || data.page !== page ||
                    !validItems(data.items,pageSize) || !validItems(data.selected,maxSelected))
                    throw Error("关联记录数据异常，请重新加载。");
                if (revision === undefined) {
                    revision = data.target_revision;
                    original = data.selected;
                    items = original.slice();
                    $("Notice").textContent = (data.target_name || "未命名数据库") + " · " +
                        (data.two_way ? "双向关联，保存会同步更新对方的关联字段。" : "单向关联");
                    drawSelected();
                }
                result = data;
                drawCandidates();
                $("Page").textContent = data.total ? data.page + " / " + Math.ceil(data.total/pageSize)
                    + " 页 · 共 " + data.total + " 条" : "共 0 条";
            } catch (reason) {
                if (ticket !== request || !panel.open) return;
                result = null;
                $("Page").textContent = "加载失败";
                error.textContent = String(reason);
                $("Retry").hidden = locked;
                $("Retry").onclick = () => query(page);
            } finally {
                if (ticket === request && panel.open) {
                    controls();
                    panel.setAttribute("aria-busy","false");
                }
            }
        },delay);
    }
    $("Prev").onclick = () => { if (result?.page > 1) query(result.page-1); };
    $("Next").onclick = () => { if (result?.has_more) query(result.page+1); };
    search.oninput = () => query(1,180);
    function close() {
        request++;
        clearTimeout(timer);
        panel.close();
        panel.remove();
    }
    $("Cancel").onclick = () => { if (!panel.inert) close(); };
    panel.oncancel = event => { event.preventDefault(); $("Cancel").click(); };
    panel.onclose = () => panel.remove();
    $("Save").onclick = async () => {
        if (panel.inert || !panel.open || locked || !result || !dirty()) return;
        panel.inert = true;
        panel.setAttribute("aria-busy","true");
        error.textContent = "";
        try {
            await save({target_revision:revision,items:items.map(item => item.id)});
            close();
        } catch (reason) {
            panel.inert = false;
            panel.setAttribute("aria-busy","false");
            error.textContent = String(reason);
        }
    };
    document.body.append(panel);
    panel.showModal();
    search.focus();
    query(1);
}
