const states = {referenced:"确定引用", uncertain:"无法确定", unused:"未发现引用"};
function element(tag, text) {
    const el = document.createElement(tag);
    if (text) el.textContent = text;
    return el;
}
export async function assetReport(api, book, jump) {
    const dialog = element("dialog");
    dialog.id = "assetReport";
    dialog.setAttribute("aria-label","检查附件引用");
    dialog.onclose = () => dialog.remove();
    const header = element("div");
    header.className = "row";
    const close = element("button","关闭");
    close.id = "assetReportClose";
    close.onclick = () => dialog.close();
    header.append(element("h3","检查附件引用"),close);
    const info = element("p","正在分析本地副本…");
    info.setAttribute("role","status");
    dialog.append(header,info);
    document.body.append(dialog);
    dialog.showModal();
    let assets;
    try {
        assets = await api("asset_usage", {book});
    } catch (error) {
        info.textContent = String(error);
        return;
    }
    if (!dialog.open) return;
    info.textContent = "包含同批导入内容、历史及回收站。未扫描外部文件和插件，未发现引用的附件仍可能在使用。";
    const tools = element("div");
    tools.className = "row";
    const filter = element("select");
    filter.id = "assetStatus";
    filter.setAttribute("aria-label","引用情况");
    filter.append(new Option("全部 · " + assets.length, ""));
    for (const [status,label] of Object.entries(states)) {
        filter.append(new Option(label + " · " + assets.filter(a=>a.status===status).length,status));
    }
    const query = element("input");
    query.type = "search";
    query.placeholder = "按文件路径筛选";
    query.setAttribute("aria-label",query.placeholder);
    tools.append(filter,query);
    const list = element("div");
    list.id = "assetMatches";
    const more = element("button","显示更多");
    const summary = element("small");
    let matches, limit;
    function draw() {
        const shown = matches.slice(limit,limit+80);
        for (const asset of shown) {
            const entry = element("div");
            entry.dataset.status = asset.status;
            entry.append(element("span",asset.path),element("small",states[asset.status] + " · " + asset.bytes.toLocaleString() + " B · " + asset.reason));
            if (asset.note) {
                const button = element("button","打开相关文档");
                button.onclick = () => { dialog.close(); jump(asset.note); };
                entry.append(button);
            }
            list.append(entry);
        }
        limit += shown.length;
        more.hidden = limit >= matches.length;
        summary.textContent = "显示 " + limit + " / " + matches.length + " 个附件";
    }
    function search() {
        const text = query.value.trim().toLocaleLowerCase();
        matches = assets.filter(a => (!filter.value || a.status === filter.value) && a.path.toLocaleLowerCase().includes(text));
        limit = 0;
        list.replaceChildren();
        list.scrollTop = 0;
        draw();
    }
    filter.onchange = query.oninput = search;
    more.onclick = draw;
    dialog.append(tools,summary,list,more);
    search();
}
