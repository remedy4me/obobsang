const mathNS = "http://www.w3.org/1998/Math/MathML";
const tags = new Set([
    "math","mrow","mi","mn","mo","mtext","ms","mspace","mfrac","msqrt","mroot",
    "msub","msup","msubsup","munder","mover","munderover","mmultiscripts","mprescripts",
    "none","mtable","mtr","mtd","mpadded","mphantom","mstyle","menclose"
]);
// The converter adds layout hints to these elements. Ignore those attributes
// entirely instead of applying CSS originating in a document.
const layoutHints = new Set(["mtable","mtd","mspace","mfrac","mrow","mpadded"]);
const bool = /^(true|false)$/;
const length = /^(?:0|[-+]?(?:\d{1,2}(?:\.\d{1,8})?|\.\d{1,8})(?:em|ex|px|pt|mu|%))$/;
const attributes = new Map([
    ["display",/^(block|inline)$/],
    ["mathvariant",/^(normal|italic|bold|bold-italic|double-struck|monospace|sans-serif|script|fraktur)$/],
    ["form",/^(prefix|infix|postfix)$/],
    ["scriptlevel",/^[012]$/],
    ["rowalign",/^(top|bottom|center|baseline|axis)$/],
    ["columnalign",/^(left|right|center)( (left|right|center)){0,31}$/],
    ["notation",/^(box|circle|updiagonalstrike|downdiagonalstrike|horizontalstrike|verticalstrike)$/]
]);
for (const name of ["stretchy","symmetric","movablelimits","largeop","fence","separator",
    "accent","accentunder","displaystyle","bevelled"]) attributes.set(name,bool);
for (const name of ["width","height","depth","lspace","rspace","voffset","minsize","maxsize",
    "linethickness","columnspacing","rowspacing"]) attributes.set(name,length);

// Treat the IPC response as untrusted. Parse XML without DTDs or processing
// instructions, then copy only MathML presentation nodes and typed attributes.
function rebuild(xml,display) {
    if (typeof xml !== "string" || xml.length > 262144 || /<!|<\?/.test(xml)) return null;
    const doc = new DOMParser().parseFromString(xml,"application/xml");
    const root = doc.documentElement;
    if (root?.localName !== "math" || (root.namespaceURI && root.namespaceURI !== mathNS)) return null;
    let count = 0;
    function copy(node,depth) {
        if (depth > 64 || ++count > 4096) throw Error("公式过于复杂");
        if (node.nodeType === Node.TEXT_NODE) return document.createTextNode(node.data);
        const tag = node.localName;
        if (node.nodeType !== Node.ELEMENT_NODE || node.prefix || node.namespaceURI !== root.namespaceURI ||
            !tags.has(tag) || (depth && tag === "math")) throw Error("不支持的公式节点");
        const el = document.createElementNS(mathNS,tag);
        for (const attr of node.attributes) {
            if (!depth && attr.name === "xmlns" && attr.value === mathNS) continue;
            if (attr.name === "style" && layoutHints.has(tag)) continue;
            if (attr.namespaceURI || !attributes.get(attr.name)?.test(attr.value)) throw Error("不支持的公式属性");
            el.setAttribute(attr.name,attr.value);
        }
        for (const child of node.childNodes) el.append(copy(child,depth+1));
        return el;
    }
    const math = copy(root,0);
    math.setAttribute("display",display ? "block" : "inline");
    return {math,count};
}

function showSource(source) {
    const dialog = document.createElement("dialog");
    dialog.id = "formulaDialog";
    dialog.setAttribute("aria-labelledby","formulaHeading");
    const header = document.createElement("div");
    header.className = "row";
    const heading = document.createElement("h3");
    heading.id = "formulaHeading";
    heading.textContent = "公式源码";
    const close = document.createElement("button");
    close.type = "button";
    close.id = "formulaClose";
    close.textContent = "关闭";
    close.onclick = () => dialog.close();
    const text = document.createElement("pre");
    text.id = "formulaSource";
    text.tabIndex = 0;
    text.textContent = source;
    header.append(heading,close);
    dialog.append(header,text);
    dialog.onclose = () => dialog.remove();
    document.body.append(dialog);
    dialog.showModal();
}

// Keep visible TeX searchable after MathML replaces the fallback text.
const sources = new WeakMap();
export function formulaText(node) {
    return sources.get(node);
}

const jobs = new Map();
const waiting = new WeakMap();
const cache = new Map();
const encoder = new TextEncoder();
let active = 0;

function finish(host,math) {
    observer.unobserve(host);
    waiting.delete(host);
    if (!math || !host.isConnected) return;
    host.replaceChildren(math.cloneNode(true));
    host.classList.replace("formula-fallback","formula-ready");
}

async function send(batch) {
    active++;
    try {
        const items = batch.map(job => job.item);
        let results;
        try {
            results = await window.__TAURI__.core.invoke("dispatch",{action:{op:"render_math",items}});
        } catch { /* Keep the original source when the renderer is unavailable. */ }
        const valid = Array.isArray(results) && results.length === batch.length;
        batch.forEach((job,i) => {
            jobs.delete(job.key);
            if (!job.hosts.size) return;
            let result;
            if (valid) {
                try { result = rebuild(results[i],job.item.display); }
                catch { /* One unsupported result must not affect its siblings. */ }
            }
            if (result && result.count <= 128 && results[i].length <= 8192 && job.size <= 4096) {
                if (cache.size >= 32) cache.delete(cache.keys().next().value);
                cache.set(job.key,result.math);
            }
            for (const host of job.hosts) finish(host,result?.math);
        });
    } finally {
        active--;
        drain();
    }
}

function drain() {
    while (active < 2) {
        const batch = [];
        let size = 0;
        for (const job of jobs.values()) {
            if (job.sent) continue;
            if (batch.length === 32 || size + job.size > 65536) break;
            size += job.size;
            job.sent = true;
            batch.push(job);
        }
        if (!batch.length) break;
        void send(batch);
    }
}

function dequeue(host) {
    const state = waiting.get(host);
    const job = state && jobs.get(state.key);
    if (!job) return;
    job.hosts.delete(host);
    if (!job.sent && !job.hosts.size) jobs.delete(job.key);
}

const observer = new IntersectionObserver(entries => {
    for (const {target:host,isIntersecting} of entries) {
        const state = waiting.get(host);
        if (!state) continue;
        if (!isIntersecting || !host.isConnected) {
            dequeue(host);
            continue;
        }
        const cached = cache.get(state.key);
        if (cached) {
            finish(host,cached);
            continue;
        }
        let job = jobs.get(state.key);
        if (!job) {
            job = {...state,hosts:new Set(),sent:false};
            jobs.set(job.key,job);
        }
        job.hosts.add(host);
    }
    drain();
},{rootMargin:"200px 0px"});

// Observe only mounted formulas. Removed recipients are dropped from queued
// and in-flight jobs; a late response cannot update another document.
function track(node) {
    if (node.nodeType !== Node.ELEMENT_NODE) return;
    function sync(host) {
        if (!waiting.has(host)) return;
        if (host.isConnected) observer.observe(host);
        else {
            observer.unobserve(host);
            dequeue(host);
        }
    }
    sync(node);
    if (node.childElementCount) node.querySelectorAll(".formula-fallback").forEach(sync);
}
const mounts = new MutationObserver(records => {
    for (const record of records) {
        record.removedNodes.forEach(track);
        record.addedNodes.forEach(track);
    }
});
let watching = false;

export function formula(source,displayBool) {
    const host = document.createElement("span");
    const display = Boolean(displayBool);
    const text = typeof source === "string" ? source : "";
    host.className = "formula formula-fallback " + (display ? "formula-display" : "formula-inline");
    host.tabIndex = 0;
    host.setAttribute("role","button");
    host.setAttribute("aria-haspopup","dialog");
    host.title = "查看公式源码";
    sources.set(host,text);
    host.textContent = text;
    host.onclick = event => {
        event.stopPropagation();
        showSource(text);
    };
    host.onkeydown = event => {
        if (event.key === "Enter" || event.key === " ") {
            event.preventDefault();
            event.stopPropagation();
            showSource(text);
        }
    };
    if (text.length <= 32768 && text.trim()) {
        const size = encoder.encode(text).length;
        if (size <= 32768) {
            waiting.set(host,{key:(display ? "d" : "i")+text,item:{source:text,display},size});
            if (!watching) {
                mounts.observe(document.documentElement,{childList:true,subtree:true});
                watching = true;
            }
        }
    }
    return host;
}
