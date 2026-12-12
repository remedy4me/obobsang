const pageSize = 8;
const titleOf = note => note.title || "无标题";
const direction = row => [
    row.incoming && "引用本文 " + row.incoming,
    row.outgoing && "本文引用 " + row.outgoing
].filter(Boolean).join(" · ");

function svg(tag, attrs = {}) {
    const node = document.createElementNS("http://www.w3.org/2000/svg", tag);
    for (const [name, value] of Object.entries(attrs)) node.setAttribute(name, value);
    return node;
}

function control(tag, text, className) {
    const element = document.createElement(tag);
    if (text) element.textContent = text;
    if (className) element.className = className;
    return element;
}

function draw(canvas, list, graph, rows, select) {
    const marker = svg("marker", {
        id:"graph-arrow", viewBox:"0 0 10 10", refX:9, refY:5,
        markerWidth:6, markerHeight:6, orient:"auto-start-reverse"
    });
    marker.append(svg("path", {d:"M0 0 L10 5 L0 10 Z"}));
    const defs = svg("defs");
    defs.append(marker);
    canvas.replaceChildren(defs);
    list.replaceChildren();
    function node(note, x, y, isCenter = false) {
        const group = svg("g", {
            transform:"translate(" + x + " " + y + ")",
            class:isCenter ? "graph-center" : "graph-node", "data-id":note.id
        });
        const title = svg("title");
        title.textContent = titleOf(note);
        const label = svg("text", {"text-anchor":"middle", y:5});
        const chars = Array.from(title.textContent);
        label.textContent = chars.length > 8 ? chars.slice(0,7).join("") + "…" : title.textContent;
        group.append(title, svg("rect",{x:-68, y:-18, width:136, height:36, rx:12}), label);
        canvas.append(group);
        return group;
    }
    rows.forEach((row, i) => {
        const angle = i * 2 * Math.PI / rows.length - Math.PI / 2;
        const x = 239 * Math.cos(angle), y = 158 * Math.sin(angle);
        const gap = Math.min(74 / Math.abs(x), 24 / Math.abs(y));
        const line = svg("line", {
            x1:x * gap, y1:y * gap, x2:x * (1-gap), y2:y * (1-gap),
            "stroke-width":Math.min(5, 1 + Math.log2(row.incoming + row.outgoing))
        });
        if (row.incoming) line.setAttribute("marker-start","url(#graph-arrow)");
        if (row.outgoing) line.setAttribute("marker-end","url(#graph-arrow)");
        canvas.append(line);
        const group = node(row,x,y);
        const button = control("button", "", "graph-open");
        button.dataset.id = row.id;
        button.append(control("b", titleOf(row)), control("small", direction(row) + " · " + row.book));
        button.title = button.innerText || titleOf(row);
        list.append(button);
        group.onclick = button.onclick = () => select(row.id);
        const highlight = active => {
            for (const el of [button, line, group]) el.classList.toggle("highlight",active);
        };
        group.onmouseenter = button.onmouseenter = button.onfocus = () => highlight(true);
        group.onmouseleave = button.onmouseleave = button.onblur = () => highlight(false);
    });
    node(graph,0,0,true);
}

export async function openGraph(api, id, onSelect) {
    const graph = await api("graph", {id});
    const panel = control("dialog");
    panel.id = "graphDialog";
    panel.setAttribute("aria-labelledby","graphTitle");
    const header = control("div","","row");
    const heading = control("h3","局部关系图 · " + titleOf(graph));
    heading.id = "graphTitle";
    const close = control("button","关闭","graph-close");
    close.onclick = () => panel.close();
    header.append(heading,close);
    const filters = control("div","","row");
    const query = control("input");
    query.type = "search";
    query.placeholder = "筛选标题或笔记本";
    query.setAttribute("aria-label",query.placeholder);
    const filter = control("select");
    filter.setAttribute("aria-label","引用方向");
    filter.append(new Option("全部方向",""), new Option("引用本文","incoming"), new Option("本文引用","outgoing"));
    filters.append(query,filter);
    const body = control("div","","graph-body");
    // The button list supplies the full keyboard and screen-reader equivalent.
    const canvas = svg("svg",{viewBox:"-320 -190 640 380", "aria-hidden":"true"});
    const list = control("nav");
    list.setAttribute("aria-label","打开关联文档");
    body.append(canvas,list);
    const navigation = control("div","","row");
    const prev = control("button","上一页"), next = control("button","下一页");
    const status = control("span");
    status.setAttribute("role","status");
    navigation.append(prev,status,next);
    const hint = control("p","箭头指向被引用的文档，数字为不同目标块的数量。");
    if (graph.total > graph.neighbors.length) {
        hint.textContent += "共 " + graph.total + " 篇，仅展示引用块数量最多的 " + graph.neighbors.length + " 篇。";
    }
    panel.append(header,filters,body,navigation,hint);
    const select = target => {
        panel.close();
        onSelect(target);
    };
    let page = 0;
    function render() {
        const term = query.value.trim().toLowerCase();
        const matching = graph.neighbors.filter(row =>
            (!filter.value || row[filter.value]) &&
            (titleOf(row) + " " + row.book).toLowerCase().includes(term));
        const start = page * pageSize;
        const current = matching.slice(start,start+pageSize);
        draw(canvas,list,graph,current,select);
        list.scrollTop = 0;
        prev.disabled = !page;
        next.disabled = start + pageSize >= matching.length;
        status.textContent = matching.length
            ? (start+1) + "–" + (start+current.length) + " / " + matching.length + " 篇"
            : graph.total ? "没有匹配的文档" : "暂无关联文档";
    }
    query.oninput = filter.onchange = () => { page = 0; render(); };
    prev.onclick = () => { page--; render(); };
    next.onclick = () => { page++; render(); };
    panel.onclose = () => panel.remove();
    render();
    document.body.append(panel);
    panel.showModal();
    query.focus();
}
