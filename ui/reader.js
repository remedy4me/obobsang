import {highlightCode} from "./code-highlight.js";
import { tableGrid } from "./table-grid.js";
import {pdfLink} from "./pdf-link.js";
import {formula} from "./math.js";
import {renderTitle, richCell} from "./rich.js";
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
    u:"u", sub:"sub", sup:"sup", tag:"mark"
}));
const mediaTypes = new Map(Object.entries({
    png:"image/png", jpg:"image/jpeg", jpeg:"image/jpeg", gif:"image/gif",
    webp:"image/webp"
}));

// Extract only a local block ID. No part of the original URI is navigated.
function blockTarget(href) {
    if (typeof href !== "string") return null;
    return /^siyuan:\/\/blocks\/(\d{14}-[a-z0-9]{7})(?:[?#][^\s]*)?$/.exec(href)?.[1];
}

function mark(node, jump, attachment) {
    const target = blockTarget(node.TextMarkAHref);
    const anchor = node.TextMarkBlockRefID || target;
    const kinds = new Set(String(node.TextMarkType || "").split(/\s+/));
    const math = kinds.has("inline-math");
    const text = node.TextMarkTextContent || node.TextMarkInlineMathContent || anchor || "";
    let el = math ? formula(node.TextMarkInlineMathContent ?? text,false) : document.createElement("span");
    if (anchor || attachment) {
        const link = attachment || document.createElement("button");
        link.type = "button";
        if (!attachment) {
            link.className = target === anchor ? "reference internal-link" : "reference";
            link.dataset.target = anchor;
            link.title = anchor;
            link.textContent = math ? " ↗" : text;
            link.onclick = () => jump(anchor);
            if (math) link.setAttribute("aria-label","跳转到引用块 "+anchor);
        }
        if (math) {
            // Both controls are keyboard accessible. A source inspection must
            // not also navigate away or download a linked attachment.
            const pair = document.createElement("span");
            pair.append(el,link);
            el = pair;
        } else {
            el = link;
        }
    } else if (!math) el.textContent = text;
    for (const type of kinds) {
        if (!formats.has(type)) continue;
        const wrap = document.createElement(formats.get(type));
        wrap.append(el);
        el = wrap;
    }
    return el;
}

function orderedStart(node) {
    const item = node.Children?.find(child => child.Type === "NodeListItem");
    // Old documents can contain Num = -1. Fall back to normal numbering.
    return [node.ListData?.Start, node.ListData?.Num, item?.ListData?.Num]
        .find(n => Number.isInteger(n) && n >= 0 && n <= 2147483647) ?? 1;
}

function taskMarker(item, node, toggle) {
    const marker = node.Children?.find(child => child.Type === "NodeTaskListItemMarker");
    if (!marker && node.ListData?.Typ !== 3 && typeof node.ListData?.Checked !== "boolean") return;
    const box = document.createElement("input");
    box.type = "checkbox";
    const code = marker?.TaskListItemMarker ?? 0;
    const custom = ![0,32,88,120].includes(code) || !["","[ ]","[x]","[X]"].includes(marker?.Data ?? "");
    box.disabled = !toggle || !node.ID || custom || (!marker && node.ListData?.Typ !== 3);
    box.checked = code !== 0 ? code !== 32 : marker
        ? marker.TaskListItemChecked === true || /^\[x\]$/i.test(marker.Data)
        : node.ListData?.Checked === true;
    if (!box.disabled) {
        box.onchange = () => {
            const checked = box.checked;
            // Keep the persisted state until the revision check and save succeed.
            box.checked = !checked;
            box.disabled = true;
            toggle(node.ID, checked).finally(() => { box.disabled = false; });
        };
    }
    box.setAttribute("aria-label",box.checked ? "任务已完成" : "任务未完成");
    item.classList.add("task-item");
    item.dataset.checked = String(box.checked);
    item.append(box);
}

function language(node) {
    const info = node.Children?.find(child => child.Type === "NodeCodeBlockFenceInfoMarker");
    const encoded = info?.CodeBlockInfo || node.CodeBlockInfo;
    if (typeof encoded !== "string" || encoded.length > 256) return "";
    // Lute serializes the fence info as base64. Only display a language token.
    try {
        const token = atob(encoded).trim().split(/\s+/)[0];
        return /^[a-zA-Z0-9+#_.-]{1,40}$/.test(token) ? token : "";
    } catch { return ""; }
}

export function reader(container, outline, jump, view, download, recognize, pdf, playback) {
    const title = document.getElementById("richTitle");
    const urls = new Set();
    let observer;
    let generation = 0;
    function reset() {
        generation++;
        playback?.reset();
        title?.replaceChildren();
        document.getElementById("richSourceDialog")?.close();
        observer?.disconnect();
        urls.forEach(url => URL.revokeObjectURL(url));
        urls.clear();
        container.replaceChildren();
        outline.replaceChildren();
        outline.hidden = true;
        container.hidden = true;
    }
    function render(doc, resources, toggle, titleNodes, headingNumbers = {}, databases = {}) {
        reset();
        if (toggle) playback?.bind(doc);
        renderTitle(title,titleNodes,node => mark(node,jump));
        const session = generation;
        const assets = new Map();
        for (const item of resources) if (!assets.has(item.path)) assets.set(item.path, item);
        const headings = [];
        const hosts = new WeakMap();
        const loading = new WeakMap();
        observer = new IntersectionObserver(entries => {
            for (const entry of entries) {
                if (!entry.isIntersecting) continue;
                observer.unobserve(entry.target);
                loading.get(entry.target)?.();
            }
        }, {root:container, rootMargin:"300px"});
        function image(node) {
            const src = node.Children?.find(c => c.Type === "NodeLinkDest")?.Data;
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
                    const child = document.createElement("img");
                    child.alt = key;
                    child.onerror = () => holder.textContent = "无法显示附件 · " + key;
                    child.src = url;
                    holder.replaceChildren(child);
                    if (recognize && toggle && node.Type === "NodeImage" && ["image/png","image/jpeg"].includes(mime)) {
                        child.dataset.assetId = String(item.id);
                        const button = document.createElement("button");
                        button.type = "button";
                        button.className = "ocr-open";
                        button.textContent = "识别文字";
                        button.title = "在本机识别并校对图片文字";
                        button.onclick = () => recognize(item.id);
                        holder.append(button);
                    }
                } catch (error) {
                    holder.textContent = String(error);
                }
            });
            observer.observe(holder);
            return holder;
        }
        const tableCells = new WeakMap();
        const syntaxBudget={left:5000};
        function build(node) {
            const kind = node.Type;
            if (playback && toggle) {
                const control=playback.render(node);
                if (control) return control;
            }
            if (pdf && toggle && ["NodeTextMark","NodeLink","NodeFileAnnotationRef"].includes(kind)) {
                const button = pdfLink(node,assets,pdf);
                if (button) return kind === "NodeTextMark" ? mark(node,jump,button) : button;
            }
            if (kind === "NodeTextMark" && !blockTarget(node.TextMarkAHref) && assets.has(node.TextMarkAHref)) {
                const file = assets.get(node.TextMarkAHref);
                const btn = document.createElement("button");
                btn.className = "attachment";
                btn.textContent = "↓ " + (node.TextMarkTextContent || file.path);
                btn.title = "保存至下载目录";
                btn.onclick = () => download(file.id);
                return mark(node,jump,btn);
            }
            if (kind === "NodeTextMark") return mark(node, jump);
            if (kind === "NodeMathBlock") {
                const content = node.Children?.find(child => child.Type === "NodeMathBlockContent");
                const source = content?.Data ?? node.Data;
                if (typeof source === "string") {
                    const el = formula(source,true);
                    if (node.ID) el.dataset.block = node.ID;
                    if (content?.ID && content.ID !== node.ID) {
                        const outer = document.createElement("div");
                        outer.dataset.block = content.ID;
                        outer.append(el);
                        return outer;
                    }
                    return el;
                }
            }
            if (kind === "NodeLink") {
                const href = node.Children?.find(child => child.Type === "NodeLinkDest")?.Data;
                if (blockTarget(href)) {
                    const label = node.Children.find(child => child.Type === "NodeLinkText")?.Data;
                    return mark({TextMarkAHref:href,TextMarkTextContent:label},jump);
                }
            }
            if (kind === "NodeImage") return image(node);
            if (["NodeAudio","NodeVideo"].includes(kind)) return document.createTextNode("〔媒体不可用〕");
            if (kind === "NodeAttributeView") {
                const btn = document.createElement("button");
                const database = databases[node.AttributeViewID];
                if (database?.file) btn.dataset.avFile = String(database.file);
                btn.textContent = database?.name ? database.name+" ↗" : "打开数据库 ↗";
                if (node.ID) btn.dataset.block = node.ID;
                btn.dataset.av = node.AttributeViewID || "";
                btn.onclick = () => view(node.AttributeViewID, node.ID);
                return btn;
            }
            if (kind?.endsWith("Marker") || kind === "NodeKramdownSpanIAL" || kind === "NodeKramdownBlockIAL") return document.createTextNode("");
            let tag = tags.get(kind);
            if (kind === "NodeHeading") tag = "h" + Math.min(6,Math.max(1,Number(node.HeadingLevel) || 1));
            if (kind === "NodeList") tag = node.ListData?.Typ === 1 ? "ol" : "ul";
            if (kind === "NodeCodeSpan") tag = node.Children?.length ? "span" : "code";
            if (kind === "NodeTable") {
                const layout = tableGrid(node);
                layout?.rows.forEach((row, r) => row.Children.forEach((cell, c) =>
                    tableCells.set(cell, layout.slots[r * layout.width + c])));
            }
            const span = tableCells.get(node);
            if (span && span.cell !== node) return document.createTextNode("");
            if (kind === "NodeTableCell") tag = span ? (span.r ? "td" : "th") : (node.Data === "th" ? "th" : "td");
            if (!tag && !node.Children?.length) return document.createTextNode(node.Data || "");
            const el = document.createElement(tag || "div");
            if (node.ID) el.dataset.block = node.ID;
            if (kind === "NodeTableCell") {
                if (span?.h > 1) el.rowSpan = span.h;
                if (span?.w > 1) el.colSpan = span.w;
                const align = ["","left","center","right"][node.TableCellAlign];
                if (align) el.style.textAlign = align;
                if (richCell(el,node,build)) return el;
            }
            if (tag === "ol") el.start = orderedStart(node);
            if (kind === "NodeListItem") taskMarker(el,node,toggle);
            if (kind === "NodeCodeBlock") {
                const lang = language(node);
                if (lang) {
                    el.dataset.language = lang;
                    el.setAttribute("aria-label",lang + " 代码");
                }
                if (!node.Children?.length) {
                    const code = document.createElement("code");
                    code.textContent = node.Data || "";
                    el.append(code);
                    highlightCode(code,lang,syntaxBudget);
                    return el;
                }
            }
            if (node.Children?.length) {
                for (const child of node.Children) {
                    const childEl=build(child);
                    if (["NodeDocument","NodeList","NodeListItem","NodeBlockquote","NodeSuperBlock","NodeCallout"].includes(kind))
                        hosts.set(child,childEl);
                    el.append(childEl);
                }
            } else if (node.Data && !["td","th","br","hr"].includes(tag)) el.textContent = node.Data;
            if (kind === "NodeCodeBlock") highlightCode(el.querySelector(":scope > code"),el.dataset.language,syntaxBudget);
            if (kind === "NodeHeading" || kind === "NodeParagraph") hosts.set(node,el);
            if (kind === "NodeHeading") {
                // Generated numbers stay outside the text copied or searched.
                const number = node.ID && headingNumbers?.[node.ID];
                if (typeof number === "string" && /^[1-9]\d{0,9}(?:\.[1-9]\d{0,9}){0,5}$/.test(number)) {
                    el.dataset.headingNumber = number;
                }
                headings.push(el);
            }
            return el;
        }
        const article=build(doc);
        hosts.set(doc,article);
        container.append(article);
        container.hidden = false;
        container.scrollTop = 0;
        function rebuild() {
            outline.replaceChildren();
            outline.hidden=!headings.length;
            if (!headings.length) return;
            outline.hidden = false;
            outline.append(new Option("大纲 · " + headings.length, ""));
            headings.forEach((el,i) => {
                const prefix = el.dataset.headingNumber ? el.dataset.headingNumber + " " : "";
                outline.append(new Option(prefix + el.textContent.slice(0,80), i));
            });
            outline.onchange = () => {
                if (outline.value !== "") headings[Number(outline.value)].scrollIntoView({block:"start"});
                outline.value = "";
            };
        }
        rebuild();
        return {hosts,jump,makeScope:build,bindScope(el,node) {
            el.dataset.block=node.ID;
            if (node.Type==="NodeListItem" && node.ListData?.Typ===3) {
                el.querySelector(":scope > input[type=checkbox]")?.remove();
                taskMarker(el,node,toggle);
                el.prepend(el.lastChild);
            }
        },renderMark:node=>mark(node,jump),rebuildHeadings() {
            headings.length=0;
            for (const h of container.querySelectorAll("h1,h2,h3,h4,h5,h6")) headings.push(h);
            rebuild();
        },updateHeading(el) {
            const option = outline.options[headings.indexOf(el)+1];
            const prefix = el.dataset.headingNumber ? el.dataset.headingNumber + " " : "";
            if (option) option.text = prefix + el.textContent.slice(0,80);
        }};
    }
    return {reset,render};
}
