const batchSize = 40;

function element(tag, id, text) {
    const node = document.createElement(tag);
    if (id) node.id = id;
    if (text != null) node.textContent = text;
    return node;
}

function row(item, navigate) {
    const button = element("button");
    button.className = "reference-item";
    button.dataset.sourceBlock = item.source_block;
    button.dataset.targetBlock = item.target_block;

    const unresolved = item.target == null;
    const toSource = item.incoming || unresolved;
    const title = toSource ? item.source_title : item.target_title;
    const summary = element("span");
    summary.className = "reference-summary";
    summary.append(element("span", null, item.incoming ? "引用了本文" : "本文引用"));
    if (item.in_title) summary.append(element("span", null, "标题内引用"));
    if (unresolved) summary.append(element("span", null, "未解析"));
    summary.append(element("strong", null, title || "无标题"));
    button.append(summary);
    const label = element("span", null, "「" + (item.text || item.target_block) + "」");
    label.className = "reference-anchor";
    button.append(label);
    if (item.context && item.context !== item.text) {
        const context = element("span", null, item.context);
        context.className = "reference-context";
        button.append(context);
    }
    const hint = element("span", null, unresolved
        ? "目标块 " + item.target_block + " · 定位来源"
        : toSource ? "定位来源块" : "打开目标块");
    hint.className = "reference-action";
    button.append(hint);
    button.onclick = () => toSource
        ? navigate(item.source, item.source_block)
        : navigate(item.target, item.target_block);
    return button;
}

export function openReferences(result, jumpToBlock) {
    const dialog = element("dialog", "referencesDialog");
    dialog.setAttribute("aria-labelledby", "referencesHeading");
    const header = element("div");
    header.className = "row";
    const close = element("button", "referencesClose", "关闭");
    header.append(element("h3", "referencesHeading", "文档中的块引用"), close);
    const filters = element("div", "referencesFilters");
    const direction = element("select", "referencesDirection");
    direction.setAttribute("aria-label", "引用方向");
    direction.append(new Option("全部引用", "all"), new Option("引用了本文", "incoming"),
        new Option("本文引用", "outgoing"), new Option("未解析", "unresolved"));
    const search = element("input", "referencesSearch");
    search.type = "search";
    search.placeholder = "搜索标题、正文摘要或锚文本";
    search.setAttribute("aria-label", search.placeholder);
    filters.append(direction, search);
    const status = element("div", "referencesStatus");
    status.setAttribute("role", "status");
    const results = element("div", "referencesResults");
    const more = element("button", "referencesMore");
    dialog.append(header, filters, status, results, more);

    function navigate(id, block) {
        if (!dialog.open) return;
        dialog.close();
        return jumpToBlock(id, block);
    }

    const entries = result.items.map(item => ({
        item,
        text: [item.source_title, item.target_title, item.context, item.text,
            item.source_block, item.target_block].join("\n").toLowerCase()
    }));
    let matches, shown;
    function appendBatch(focusNew) {
        const next = matches.slice(shown, shown + batchSize).map(({item}) => row(item, navigate));
        shown += next.length;
        results.append(...next);
        more.hidden = shown >= matches.length;
        more.textContent = "显示更多（剩余 " + (matches.length - shown) + " 条）";
        status.textContent = (matches.length ? "已显示 " + shown + " / " + matches.length + " 条"
            : entries.length ? "没有匹配的引用" : "此文档暂无块引用")
            + (result.truncated ? " · 仅在已加载的 " + entries.length + " 条引用中筛选" : "");
        if (focusNew) next[0]?.focus();
    }

    function filter() {
        const query = search.value.trim().toLowerCase();
        matches = entries.filter(({item, text}) =>
            (direction.value === "all" ||
             (direction.value === "incoming" && item.incoming) ||
             (direction.value === "outgoing" && !item.incoming) ||
             (direction.value === "unresolved" && item.target == null)) &&
            text.includes(query));
        shown = 0;
        results.replaceChildren();
        results.scrollTop = 0;
        appendBatch(false);
    }
    search.oninput = direction.onchange = filter;
    more.onclick = () => appendBatch(true);
    close.onclick = () => dialog.close();
    dialog.onclose = () => dialog.remove();
    document.body.append(dialog);
    filter();
    dialog.showModal();
    search.focus();
}
