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

export async function openGraph(api, id, onSelect, book) {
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
    const modes = control("div","","graph-modes");
    const local = control("button","局部图"), global = control("button","全局图");
    local.id = "graphLocal";
    global.id = "graphGlobal";
    local.setAttribute("aria-pressed","true");
    global.setAttribute("aria-pressed","false");
    const backlinks=control("button","反链"), mentions=control("button","未链接提及");
    backlinks.id="graphBacklinks";
    mentions.id="graphMentions";
    modes.append(local,global,backlinks,mentions);
    modes.hidden = !book;
    header.insertBefore(modes,close);
    panel.append(header,filters,body,navigation,hint);
    const select = (target,block) => {
        panel.close();
        onSelect(target,block);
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
    let atlas;
    const related=relationList(api,panel,id,select);
    function changeMode(mode) {
        for(const button of modes.children) button.setAttribute("aria-pressed",String(button===mode));
        heading.textContent = mode.textContent+" · "+titleOf(graph);
        for (const el of [filters,body,navigation,hint]) el.hidden = mode!==local;
        if (mode===global && !atlas) atlas = globalView(api,panel,id,book,select);
        if (atlas) atlas.hidden = mode!==global;
        if (mode===backlinks || mode===mentions) related.open(mode===mentions);
        else {
            related.hide();
            (mode===global ? atlas.querySelector("input") : query).focus();
        }
    }
    for(const button of modes.children) {
        button.onclick=()=>changeMode(button);
        button.setAttribute("aria-pressed",String(button===local));
    }
    panel.onclose = () => {related.hide();panel.remove();};
    render();
    document.body.append(panel);
    panel.showModal();
    query.focus();
}

// Fixed, degree-ranked spiral layout. No physics timer or per-edge DOM nodes.
function globalView(api,panel,id,book,select) {
    const view = control("div");
    const tools = control("div","","row graph-global-tools");
    const query = control("input");
    query.type = "search";
    query.placeholder = "筛选标题或笔记本";
    query.setAttribute("aria-label",query.placeholder);
    query.id = "graphGlobalFilter";
    const scope = control("select");
    scope.id = "graphScope";
    scope.setAttribute("aria-label","全局图范围");
    scope.append(new Option("所在工作空间","workspace"),new Option("所在笔记本","book"));
    const isolated = control("input");
    isolated.id = "graphHideIsolated";
    isolated.type = "checkbox";
    const hide = control("label");
    hide.append(isolated," 隐藏孤立文档");
    const apply=control("button","搜索全部"),clear=control("button","清除");
    apply.id="graphSearchAll";
    clear.id="graphClear";
    let keyword="";
    apply.onclick=()=>{keyword=query.value.trim();load();};
    query.onkeydown=e=>{if(e.key==="Enter"&&!e.isComposing) apply.click();};
    clear.onclick=()=>{query.value=keyword="";load();};
    tools.append(query,scope,apply,clear,hide);
    const body = control("div","","graph-body");
    const canvas = control("canvas");
    canvas.id = "globalCanvas";
    canvas.setAttribute("aria-hidden","true");
    const list = control("nav");
    list.id = "globalResults";
    list.setAttribute("aria-label","打开图中文档");
    body.append(canvas,list);
    const nav = control("div","","row");
    const status = control("span");
    status.id = "globalStatus";
    status.setAttribute("role","status");
    const smaller = control("button","−"), larger = control("button","＋"), reset = control("button","复位");
    smaller.setAttribute("aria-label","缩小");
    larger.setAttribute("aria-label","放大");
    nav.append(smaller,larger,reset,status);
    const hint = control("p");
    view.append(tools,body,nav,hint);
    panel.append(view);

    const ctx = canvas.getContext("2d");
    let data, points = [], edges = [], focus, request = 0, frame, timer;
    let zoom = 1, dx = 0, dy = 0, drag;
    function invalidate() {
        if (frame) return;
        frame = requestAnimationFrame(() => {
            frame = null;
            if (panel.open && !view.hidden) paint();
        });
    }
    function home() {
        zoom = 1;
        dx = dy = 0;
        invalidate();
    }
    function paint() {
        const w = canvas.clientWidth, h = canvas.clientHeight;
        if (!w || !h) return;
        const ratio = Math.min(devicePixelRatio || 1,2);
        if (canvas.width !== Math.round(w*ratio)) canvas.width = Math.round(w*ratio);
        if (canvas.height !== Math.round(h*ratio)) canvas.height = Math.round(h*ratio);
        ctx.setTransform(ratio,0,0,ratio,0,0);
        ctx.clearRect(0,0,w,h);
        const style = getComputedStyle(canvas);
        const color = name => style.getPropertyValue("--"+name).trim();
        const active = focus && focus.neighbors;
        for (const p of points) {
            p.x = w/2 + dx + p.u*(w/2-32)*zoom;
            p.y = h/2 + dy + p.v*(h/2-25)*zoom;
            p.r = Math.min(14,(points.length > 120 ? 3 : 5) + Math.log2(1+p.neighbors.size)*0.7 + zoom-1);
        }
        // The base edges are one batched path. Only the highlighted
        // neighborhood gets direction arrows, reducing clutter on dense maps.
        ctx.lineWidth = 1;
        ctx.strokeStyle = color("muted");
        ctx.globalAlpha = active ? 0.09 : 0.27;
        ctx.beginPath();
        for (const {a,b} of edges) {
            ctx.moveTo(a.x,a.y);
            ctx.lineTo(b.x,b.y);
        }
        ctx.stroke();
        ctx.globalAlpha = 1;
        if (focus) {
            ctx.strokeStyle = ctx.fillStyle = "#c17736";
            for (const {a,b,weight} of edges) {
                if (a !== focus && b !== focus) continue;
                const gap = Math.hypot(b.x-a.x,b.y-a.y);
                if (gap < 1) continue;
                const x = (b.x-a.x)/gap, y = (b.y-a.y)/gap;
                const tx = b.x-x*b.r, ty = b.y-y*b.r;
                ctx.lineWidth = Math.min(4,1 + Math.log2(weight));
                ctx.beginPath();
                ctx.moveTo(a.x,a.y);
                ctx.lineTo(tx,ty);
                ctx.stroke();
                ctx.beginPath();
                ctx.moveTo(tx,ty);
                ctx.lineTo(tx-8*x+4*y,ty-8*y-4*x);
                ctx.lineTo(tx-8*x-4*y,ty-8*y+4*x);
                ctx.fill();
            }
        }
        const plain = color("muted"), linked = color("link") || color("ink");
        for (const p of points) {
            ctx.globalAlpha = active && focus !== p && !active.has(p) ? 0.25 : 1;
            ctx.fillStyle = p === focus || p.id === id ? "#c17736" : p.neighbors.size ? linked : plain;
            ctx.beginPath();
            ctx.arc(p.x,p.y,p.r,0,Math.PI*2);
            ctx.fill();
        }
        ctx.globalAlpha = 1;
        ctx.font = "13px system-ui,sans-serif";
        ctx.textAlign = "center";
        const labels = focus ? [focus] : points.slice(0,points.length <= 12 ? points.length : 1);
        for (const p of labels) {
            if (p.x < 0 || p.x > w || p.y < 0 || p.y > h) continue;
            const chars = Array.from(titleOf(p));
            const text = chars.length > 14 ? chars.slice(0,13).join("") + "…" : titleOf(p);
            const width = Math.min(w,ctx.measureText(text).width+14);
            const x = Math.max(width/2,Math.min(w-width/2,p.x));
            const y = p.y+p.r+26 > h ? p.y-p.r-12 : p.y+p.r+12;
            ctx.fillStyle = color("paper");
            ctx.fillRect(x-width/2,y-10,width,20);
            ctx.fillStyle = color("ink");
            ctx.fillText(text,x,y+5,width-12);
        }
    }

    function highlight(p) {
        if (p === focus) return;
        focus?.button.classList.remove("highlight");
        focus = p;
        focus?.button.classList.add("highlight");
        canvas.title = p ? titleOf(p)+" · "+p.book : "";
        invalidate();
    }

    function render() {
        if (!data) return;
        highlight(null);
        const term = query.value.trim().toLowerCase();
        const matching = data.nodes.filter(n => (titleOf(n)+" "+n.book).toLowerCase().includes(term));
        const byId = new Map(matching.map(n => [n.id,{...n,neighbors:new Set(),incoming:0,outgoing:0}]));
        edges = [];
        for (const edge of data.edges) {
            const a = byId.get(edge.source), b = byId.get(edge.target);
            if (!a || !b) continue;
            a.neighbors.add(b);
            b.neighbors.add(a);
            a.outgoing += edge.weight;
            b.incoming += edge.weight;
            edges.push({a,b,weight:edge.weight});
        }
        points = Array.from(byId.values()).filter(p => !isolated.checked || p.neighbors.size);
        points.sort((a,b) => Number(b.id===id)-Number(a.id===id) || b.neighbors.size-a.neighbors.size);
        const buttons = points.map((p,i) => {
            const radius = Math.sqrt(i/points.length);
            const angle = i*Math.PI*(3-Math.sqrt(5));
            p.u = radius*Math.cos(angle);
            p.v = radius*Math.sin(angle);
            const btn = control("button","","graph-open");
            p.button = btn;
            btn.dataset.id = p.id;
            btn.append(control("b",titleOf(p)),control("small",p.book+" · 入 "+p.incoming+" / 出 "+p.outgoing));
            btn.title = titleOf(p)+" · "+p.book;
            btn.onclick = () => select(p.id);
            btn.onmouseenter = btn.onfocus = () => highlight(p);
            btn.onmouseleave = btn.onblur = () => highlight(null);
            return btn;
        });
        list.replaceChildren(...buttons);
        list.scrollTop = 0;
        status.textContent = points.length+" 篇文档 · "+edges.length+" 条有向引用";
        hint.textContent = "悬停查看引用方向，点击打开。数字按不同目标块统计，滚轮缩放，拖动平移。";
        if (keyword) hint.textContent+=" 当前范围已按「"+keyword+"」筛选。";
        if (data.truncated || data.nodes_truncated || data.edges_truncated) {
            hint.textContent += "部分数据已截断。最多载入最近 400 篇和 1200 条引用，输入时仅筛选已载入部分，按回车搜索整个范围。";
        }
        home();
    }

    async function load() {
        const current = ++request;
        data = null;
        highlight(null);
        points = [];
        edges = [];
        list.replaceChildren();
        status.textContent = "正在读取…";
        hint.textContent = "";
        invalidate();
        try {
            const graph = await api("global_graph",{book,keyword,workspace:scope.value==="workspace"});
            if (current !== request || !panel.open) return;
            data = graph;
            render();
        } catch (error) {
            if (current === request) status.textContent = String(error);
        }
    }
    function hit(x,y) {
        let nearest, best = Infinity;
        for (const p of points) {
            const distance = (p.x-x)**2 + (p.y-y)**2;
            if (distance < best && distance < (p.r+5)**2) {
                best = distance;
                nearest = p;
            }
        }
        return nearest;
    }
    function scale(factor,x=canvas.clientWidth/2,y=canvas.clientHeight/2) {
        const next = Math.max(1,Math.min(6,zoom*factor));
        dx += (x-canvas.clientWidth/2-dx)*(1-next/zoom);
        dy += (y-canvas.clientHeight/2-dy)*(1-next/zoom);
        zoom = next;
        invalidate();
    }
    smaller.onclick = () => scale(0.8);
    larger.onclick = () => scale(1.25);
    reset.onclick = home;
    canvas.onwheel = event => {
        event.preventDefault();
        scale(event.deltaY > 0 ? 0.85 : 1.18,event.offsetX,event.offsetY);
    };
    canvas.onpointerdown = event => {
        if (event.button !== 0 || drag) return;
        canvas.setPointerCapture(event.pointerId);
        drag = {pointer:event.pointerId,x:event.offsetX,y:event.offsetY,dx,dy,moved:false};
    };
    canvas.onpointermove = event => {
        if (drag) {
            if (drag.pointer !== event.pointerId) return;
            const x = event.offsetX-drag.x, y = event.offsetY-drag.y;
            if (Math.abs(x)+Math.abs(y)>4) drag.moved = true;
            if (drag.moved) {
                dx = drag.dx+x;
                dy = drag.dy+y;
                invalidate();
            }
        } else {
            highlight(hit(event.offsetX,event.offsetY));
            canvas.classList.toggle("on-point",Boolean(focus));
        }
    };
    canvas.onpointerup = event => {
        if (!drag || drag.pointer !== event.pointerId) return;
        const click = !drag.moved;
        drag = null;
        const p = hit(event.offsetX,event.offsetY);
        if (click && p) select(p.id);
    };
    canvas.onlostpointercapture = () => { drag = null; };
    canvas.onpointerleave = () => highlight(null);
    query.oninput = () => {
        clearTimeout(timer);
        timer = setTimeout(render,120);
    };
    isolated.onchange = render;
    scope.onchange = load;
    const resize = new ResizeObserver(invalidate);
    resize.observe(canvas);
    panel.addEventListener("close", () => {
        request++;
        clearTimeout(timer);
        cancelAnimationFrame(frame);
        resize.disconnect();
    });
    load();
    return view;
}

// Only an explicit switch to one of these tabs opens a temporary reader.
// Keep typed text in the UI and submit it with Enter, including for IMEs.
function relationList(api,panel,note,select) {
    const view=control("section","","graph-relations");
    view.hidden=true;
    const form=control("form","","row");
    const query=control("input");
    query.type="search";
    query.id="graphKeyword";
    const find=control("button","查找");
    find.id="graphFind";
    const label=control("label"), children=control("input");
    children.type="checkbox";
    children.id="graphChildren";
    children.checked=true;
    label.append(children," 含子块");
    form.append(query,label,find);
    const hint=control("p");
    const list=control("div");
    list.id="graphHits";
    const pages=control("div","","row");
    const prev=control("button","上一页"), next=control("button","下一页"), status=control("span");
    status.setAttribute("role","status");
    status.id="graphHitStatus";
    pages.append(prev,next,status);
    view.append(form,hint,list,pages);
    panel.append(view);
    let serial=0, mentions=false, keyword="",active=false;
    async function load(offset=0) {
        const version=++serial;
        active=true;
        status.textContent="正在检索工作空间…";
        list.replaceChildren();
        prev.hidden=next.hidden=true;
        find.disabled=children.disabled=true;
        try {
            const page=await api("full_search",{request:{navigation:true,note,keyword,offset,mentions,children:children.checked}});
            if (version!==serial || !panel.open) return;
            for (const hit of page.items) {
                const button=control("button","","graph-hit");
                button.dataset.block=hit.block;
                button.append(control("small",hit.path));
                const body=control("span");
                const i=hit.anchor ? hit.text.toLowerCase().indexOf(hit.anchor.toLowerCase()) : -1;
                if(i<0) body.textContent=hit.text;
                else body.append(hit.text.slice(0,i),control("mark",hit.text.slice(i,i+hit.anchor.length)),hit.text.slice(i+hit.anchor.length));
                button.append(body);
                button.onclick=()=>select(hit.note,hit.block);
                list.append(button);
            }
            list.scrollTop=0;
            status.textContent=page.total ? (page.offset+1)+"–"+(page.offset+page.items.length)+" / "+page.total+" 个块" : "未找到匹配内容";
            prev.hidden=page.offset===0;
            next.hidden=page.offset+page.items.length>=page.total;
            prev.onclick=()=>load(page.offset-page.limit);
            next.onclick=()=>load(page.offset+page.limit);
        } catch(error) {
            if (version===serial) status.textContent=String(error);
        } finally {
            if (version===serial) find.disabled=children.disabled=false;
        }
    }
    children.onchange=()=>load();
    form.onsubmit=e=>{e.preventDefault();if(!find.disabled){keyword=query.value.trim();load();}};
    return {
        open(isMention) {
            mentions=isMention;
            view.hidden=false;
            query.value=keyword="";
            query.placeholder=mentions ? "筛选提及正文" : "筛选文档标题或引用内容";
            query.setAttribute("aria-label",query.placeholder);
            hint.textContent=mentions ? "按本文标题、块名称和引用锚文本查找其他文档的未链接文字，最多显示最近 64 个块。" :
                "按引用来源块列出，点击跳转。取消勾选「含子块」仅看直接引用文档标题的块。";
            query.focus();
            load();
        },
        hide() {
            serial++;
            view.hidden=true;
            list.replaceChildren();
            if(active) api("cancel_search").catch(()=>{});
            active=false;
        }
    };
}
