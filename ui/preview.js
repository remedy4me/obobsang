import {highlightCode} from "./code-highlight.js";
import {formula} from "./math.js";
// The Rust side emits a small fixed vocabulary. Neither raw HTML nor link or
// image destinations become DOM elements, attributes, or navigation requests.
const containers = new Set([
    "p", "h1", "h2", "h3", "h4", "h5", "h6", "blockquote", "pre", "ul", "ol", "li",
    "table", "tr", "em", "strong", "del", "span"
]);

function buildPreview(tokens) {
    const root = document.createDocumentFragment();
    const stack = [root];
    const syntaxBudget={left:5000};
    let alignments = [];
    for (const [op, value, extra] of tokens) {
        const parent = stack.at(-1);
        switch (op) {
        case "open": {
            let node;
            if (value === "fence") {
                const pre = document.createElement("pre");
                if (extra) pre.dataset.language = extra;
                node = document.createElement("code");
                pre.append(node);
                parent.append(pre);
            } else if (value === "thead") {
                const head = document.createElement("thead");
                node = document.createElement("tr");
                head.append(node);
                parent.append(head);
            } else if (value === "cell") {
                node = document.createElement(parent.closest("thead") ? "th" : "td");
                const alignment = alignments[parent.childElementCount];
                if (["left", "right", "center"].includes(alignment)) node.dataset.align = alignment;
                parent.append(node);
            } else if (value === "link" || value === "image") {
                node = document.createElement("span");
                node.className = value === "image" ? "md-image" : "md-link";
                node.title = value === "image" ? "预览仅显示图片说明" : "预览中的链接不可打开";
                parent.append(node);
            } else if (containers.has(value)) {
                node = document.createElement(value);
                if (value === "ol" && Number.isInteger(extra)) node.start = extra;
                if (value === "table") alignments = extra;
                parent.append(node);
            } else {
                throw new Error("无法识别预览元素");
            }
            stack.push(node);
            break;
        }
        case "close":
            if (parent.tagName==="CODE") highlightCode(parent,parent.parentElement?.dataset.language,syntaxBudget);
            stack.pop();
            break;
        case "text":
            parent.append(document.createTextNode(value));
            break;
        case "math":
            parent.append(formula(value,extra === true));
            break;
        case "code": {
            const code = document.createElement("code");
            code.textContent = value;
            parent.append(code);
            break;
        }
        case "task": {
            const box = document.createElement("input");
            box.type = "checkbox";
            box.disabled = true;
            box.checked = value === true;
            box.setAttribute("aria-label", box.checked ? "已完成" : "未完成");
            parent.closest("li")?.classList.add("md-task");
            parent.append(box);
            break;
        }
        case "hr":
        case "br":
            parent.append(document.createElement(op));
            break;
        default:
            throw new Error("无法识别预览格式");
        }
    }
    return root;
}

export function installPreview(api) {
    const editor = document.getElementById("editor");
    const source = document.getElementById("body");
    const layout = document.createElement("div");
    layout.className = "markdown-layout";
    const pane = document.createElement("article");
    pane.id = "markdownPreview";
    pane.tabIndex = 0;
    pane.setAttribute("aria-label", "Markdown 实时预览");
    pane.hidden = true;
    source.before(layout);
    layout.append(source, pane);

    const toggle = document.createElement("button");
    toggle.type = "button";
    toggle.id = "previewToggle";
    toggle.textContent = "实时预览";
    toggle.title = "并排显示 Markdown 源码与预览";
    toggle.setAttribute("aria-controls", pane.id);
    toggle.setAttribute("aria-pressed", "false");
    document.getElementById("attach").before(toggle);

    let enabled = false;
    let generation = 0;
    let timer;
    let busy = false;
    let queued = false;

    function follow() {
        if (pane.hidden) return;
        const range = source.scrollHeight - source.clientHeight;
        if (range > 0) pane.scrollTop = (source.scrollTop / range) * (pane.scrollHeight - pane.clientHeight);
    }

    function status(message) {
        const line = document.createElement("p");
        line.className = "md-status";
        line.textContent = message;
        pane.replaceChildren(line);
        pane.scrollTop = 0;
    }

    async function render() {
        if (pane.hidden) return;
        if (busy) {
            queued = true;
            return;
        }
        const current = generation;
        const text = source.value;
        if (!text.trim()) return status("输入 Markdown 后，这里会显示预览。");
        if (text.length > 1048576) return status("正文超过 1 MiB，已暂停实时预览");
        busy = true;
        try {
            const tokens = await api("preview", {text});
            if (generation !== current) return;
            pane.replaceChildren(buildPreview(tokens));
            follow();
        } catch (error) {
            if (generation === current) status(String(error));
        } finally {
            busy = false;
            if (queued) {
                queued = false;
                void render();
            }
        }
    }

    function cancel() {
        generation++;
        clearTimeout(timer);
        queued = false;
    }

    function sync() {
        cancel();
        toggle.hidden = editor.hidden || source.hidden || source.readOnly;
        pane.hidden = !enabled || toggle.hidden;
        toggle.setAttribute("aria-pressed", String(!pane.hidden));
        toggle.textContent = pane.hidden ? "实时预览" : "收起预览";
        layout.classList.toggle("is-previewing", !pane.hidden);
        editor.classList.toggle("has-preview", !pane.hidden);
        pane.replaceChildren();
        pane.scrollTop = 0;
        if (!pane.hidden) void render();
    }

    toggle.onclick = () => {
        enabled = !enabled;
        sync();
        source.focus();
    };
    source.addEventListener("scroll", follow, {passive: true});
    source.addEventListener("input", event => {
        if (pane.hidden) return;
        cancel();
        if (!event.isComposing) timer = setTimeout(render, 180);
    });
    source.addEventListener("compositionend", () => {
        if (pane.hidden) return;
        cancel();
        timer = setTimeout(render, 180);
    });
    sync();
    return {sync};
}
