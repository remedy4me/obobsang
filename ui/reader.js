const tags = new Map(Object.entries({
    NodeDocument:"article", NodeParagraph:"p", NodeBlockquote:"blockquote",
    NodeCodeBlock:"pre", NodeCodeBlockCode:"code", NodeCodeSpanContent:"code",
    NodeListItem:"li", NodeTable:"table", NodeTableRow:"tr", NodeTableHead:"thead",
    NodeThematicBreak:"hr", NodeHardBreak:"br", NodeSoftBreak:"br", NodeBr:"br",
    NodeCallout:"blockquote", NodeMindmap:"ul", NodeMindmapItem:"li",
    NodeHTMLBlock:"pre", NodeMathBlock:"pre", NodeSuperBlock:"div"
}));
const formats = new Map(Object.entries({
    strong:"strong", em:"em", code:"code", kbd:"kbd", mark:"mark", s:"s",
    u:"u", sub:"sub", sup:"sup", tag:"mark", "inline-math":"code"
}));
const mediaTypes = new Map(Object.entries({
    png:"image/png", jpg:"image/jpeg", jpeg:"image/jpeg", gif:"image/gif",
    webp:"image/webp", wav:"audio/wav", mp3:"audio/mpeg", mp4:"video/mp4", webm:"video/webm"
}));

function mark(node, jump) {
    const anchor = node.TextMarkBlockRefID;
    let el = document.createElement(anchor ? "button" : "span");
    el.textContent = node.TextMarkTextContent || node.TextMarkInlineMathContent || anchor || "";
    if (anchor) {
        el.className = "reference";
        el.title = anchor;
        el.onclick = () => jump(anchor);
    }
    for (const type of String(node.TextMarkType || "").split(" ")) {
        if (!formats.has(type)) continue;
        const wrap = document.createElement(formats.get(type));
        wrap.append(el);
        el = wrap;
    }
    return el;
}

export function reader(container, outline, jump, view, download) {
    const urls = new Set();
    let observer;
    let generation = 0;
    function reset() {
        generation++;
        observer?.disconnect();
        urls.forEach(url => URL.revokeObjectURL(url));
        urls.clear();
        container.replaceChildren();
        outline.replaceChildren();
        outline.hidden = true;
        container.hidden = true;
    }
    function render(doc, resources) {
        reset();
        const session = generation;
        const assets = new Map();
        for (const item of resources) if (!assets.has(item.path)) assets.set(item.path, item);
        const headings = [];
        const loading = new WeakMap();
        observer = new IntersectionObserver(entries => {
            for (const entry of entries) {
                if (!entry.isIntersecting) continue;
                observer.unobserve(entry.target);
                loading.get(entry.target)?.();
            }
        }, {root:container, rootMargin:"300px"});
        function media(node) {
            const src = node.Type === "NodeImage" ?
                node.Children?.find(c => c.Type === "NodeLinkDest")?.Data :
                /\bsrc=["']([^"']+)["']/.exec(node.Data)?.[1];
            const holder = document.createElement("span");
            holder.textContent = src || "附件";
            if (typeof src !== "string") return holder;
            let key = src.split(/[?#]/)[0];
            try { key = decodeURIComponent(key); } catch { return holder; }
            const item = assets.get(key);
            const mime = mediaTypes.get(key.split(".").pop().toLowerCase());
            if (!item || !mime || item.bytes > 33554432) return holder;
            loading.set(holder, async () => {
                try {
                    const data = await window.__TAURI__.core.invoke("asset", {id:item.id});
                    if (generation !== session) return;
                    const url = URL.createObjectURL(new Blob([data], {type:mime}));
                    urls.add(url);
                    const kind = mime.split("/")[0];
                    const child = document.createElement(kind === "image" ? "img" : kind);
                    if (kind === "image") child.alt = key;
                    else { child.controls = true; child.preload = "metadata"; }
                    child.onerror = () => holder.textContent = "无法显示附件 · " + key;
                    child.src = url;
                    holder.replaceChildren(child);
                } catch (error) {
                    holder.textContent = String(error);
                }
            });
            observer.observe(holder);
            return holder;
        }
        function build(node) {
            const kind = node.Type;
            if (kind === "NodeTextMark" && assets.has(node.TextMarkAHref)) {
                const file = assets.get(node.TextMarkAHref);
                const btn = document.createElement("button");
                btn.className = "attachment";
                btn.textContent = "↓ " + (node.TextMarkTextContent || file.path);
                btn.title = "保存至下载目录";
                btn.onclick = () => download(file.id);
                return btn;
            }
            if (kind === "NodeTextMark") return mark(node, jump);
            if (["NodeImage","NodeAudio","NodeVideo"].includes(kind)) return media(node);
            if (kind === "NodeAttributeView") {
                const btn = document.createElement("button");
                btn.textContent = "打开数据库 ↗";
                btn.onclick = () => view(node.AttributeViewID);
                return btn;
            }
            if (kind?.endsWith("Marker") || kind === "NodeKramdownSpanIAL") return document.createTextNode("");
            let tag = tags.get(kind);
            if (kind === "NodeHeading") tag = "h" + Math.min(6,Math.max(1,Number(node.HeadingLevel) || 1));
            if (kind === "NodeList") tag = node.ListData?.Typ === 1 ? "ol" : "ul";
            if (kind === "NodeTableCell") tag = node.Data === "th" ? "th" : "td";
            if (!tag && !node.Children?.length) return document.createTextNode(node.Data || "");
            const el = document.createElement(tag || "div");
            if (node.ID) el.dataset.block = node.ID;
            if (node.Children?.length) {
                for (const child of node.Children) el.append(build(child));
            } else if (node.Data && kind !== "NodeTableCell") el.textContent = node.Data;
            if (kind === "NodeHeading") headings.push(el);
            return el;
        }
        container.append(build(doc));
        container.hidden = false;
        container.scrollTop = 0;
        if (headings.length) {
            outline.hidden = false;
            outline.append(new Option("大纲 · " + headings.length, ""));
            headings.forEach((el,i) => outline.append(new Option(el.textContent.slice(0,80), i)));
            outline.onchange = () => {
                if (outline.value !== "") headings[Number(outline.value)].scrollIntoView({block:"start"});
                outline.value = "";
            };
        }
    }
    return {reset,render};
}
