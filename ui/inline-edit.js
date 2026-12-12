import { formula } from "./math.js";

const $ = id => document.getElementById(id);
const styles = new Set(["strong", "em", "u", "s", "mark", "code"]);

// The document API returns decoded marks. Keep the same text in the preview,
// the textarea and WebView selection offsets. Never parse it as HTML.
export function inlineLeaf(node, parent) {
    const mark = node.Type === "NodeTextMark";
    const marks = mark ? String(node.TextMarkType || "").trim().split(/\s+/) : [];
    if (marks.includes("inline-math")) {
        return {value:node.TextMarkInlineMathContent, label:"行内公式", math:"inline"};
    }
    if (node.Type === "NodeMathBlockContent") {
        return {value:node.Data, label:"公式块", math:"block"};
    }
    const basic = ["NodeParagraph","NodeHeading"].includes(parent?.Type)
        && !("ID" in node) && node.Properties?.id === undefined
        && (node.Children == null || (Array.isArray(node.Children) && !node.Children.length))
        && (!mark || (!("Data" in node) && new Set(marks).size === marks.length))
        && marks.every(style => styles.has(style))
        && Object.keys(node).every(key => !key.startsWith("TextMark")
            || (mark && ["TextMarkType","TextMarkTextContent"].includes(key)));
    return {
        value:mark ? node.TextMarkTextContent : (node.Data ?? ""),
        label:node.TextMarkType || "文本", basic, parent, plain:!mark,
    };
}

// Never join across a missing sibling: links, tags, images, formulas, etc.
// may have no textarea, but their child indices still interrupt a run.
export function rangePreview(pane, fields, deactivate) {
    const root = document.createElement("div");
    root.id = "inlineRanges";
    root.onpointerdown = deactivate;
    const runs = new Map();
    let run = [];
    function finish() {
        if (run.length < 2) return;
        const line = document.createElement("div");
        line.className = "inlineRange";
        for (const {area, leaf} of run) {
            const span = document.createElement("span");
            span.dataset.index = leaf.path.at(-1);
            if (!leaf.plain) span.dataset.styles = leaf.label;
            span.textContent = area.value;
            area.addEventListener("input", () => { span.textContent = area.value; });
            line.append(span);
        }
        runs.set(line, run);
        root.append(line);
    }
    for (const [area, leaf] of fields) {
        const prev = run.at(-1)?.leaf;
        if (!leaf.basic || !prev || prev.parent !== leaf.parent || prev.path.at(-1) + 1 !== leaf.path.at(-1)) {
            finish();
            run = [];
        }
        if (leaf.basic) run.push({area, leaf});
    }
    finish();
    if (!runs.size) return;
    root.prepend("在下方同一段内拖选文字，可跨片段设置格式");
    pane.prepend(root);

    return () => {
        const selection = window.getSelection();
        if (!selection?.rangeCount || selection.isCollapsed) return;
        const range = selection.getRangeAt(0);
        if (!range.intersectsNode(root)) return;
        const line = [...runs.keys()].find(el => el.contains(range.commonAncestorContainer));
        if (!line) return {error:"不能跨越链接、标签、公式或段落设置格式。"};
        const entries = runs.get(line);
        // Range boundaries can be on a text node, its span or the row.
        const point = (container, offset) => {
            const prefix = document.createRange();
            prefix.selectNodeContents(line);
            prefix.setEnd(container, offset);
            return prefix.toString().length;
        };
        let start = point(range.startContainer, range.startOffset);
        let end = point(range.endContainer, range.endOffset);
        if (start >= end) return {error:"请选择文字。"};
        let first = null, last;
        for (const [i, {area, leaf}] of entries.entries()) {
            if (area.value !== line.children[i].textContent) {
                return {error:"文字已更改，请先保存后重新选择。"};
            }
            const size = area.value.length;
            last = leaf.path.at(-1);
            if (first === null && start < size) first = last;
            if (end <= size) {
                if (first === last) return {area, start, end};
                return {kind:"format_range", parent:leaf.path.slice(0,-1), first, start, last, end};
            }
            if (first === null) start -= size;
            end -= size;
        }
        return {error:"选区已失效，请重新选择。"};
    };
}

export function mathError(source, inline) {
    if (!source.trim()) return "请输入公式内容。";
    if (inline && /[\r\n]/.test(source)) return "行内公式不能换行。";
    if (/[\x00-\x08\x0b\x0c\x0e-\x1f\x7f-\x9f]/.test(source)) return "公式含有无效控制字符。";
    if (new TextEncoder().encode(source).length > 32768) return "公式长度不能超过 32 KiB。";
    return "";
}

const previews = new WeakMap();
function preview(host, source, inline, immediate = false) {
    clearTimeout(previews.get(host));
    const error = mathError(source, inline);
    if (error) host.textContent = error;
    else if (immediate) host.replaceChildren(formula(source, !inline));
    else {
        // Group rapid typing, including IME input, into one conversion.
        host.textContent = source;
        previews.set(host, setTimeout(() => {
            if (host.isConnected && host.closest("dialog")?.open) {
                host.replaceChildren(formula(source, !inline));
            }
        }, 160));
    }
}

export function mathField(area, pane, kind) {
    area.dataset.math = kind;
    const host = document.createElement("div");
    host.className = "mathFieldPreview";
    pane.append(host);
    area.oninput = () => preview(host, area.value, kind === "inline");
    preview(host, area.value, kind === "inline", true);
}

export function mathControls(save, convert) {
    const dialog = document.createElement("dialog");
    dialog.id = "mathDialog";
    dialog.setAttribute("aria-labelledby", "mathHeading");
    dialog.innerHTML = `
        <h3 id="mathHeading"></h3>
        <label for="mathSource">LaTeX 源码，无需美元符号</label>
        <textarea id="mathSource" rows="4" placeholder="x^2 + y^2 = z^2" spellcheck="false"></textarea>
        <div id="mathPreview"></div>
        <p id="mathError" role="alert"></p>
        <div id="mathDecision" class="row" hidden>
            <span>放弃尚未保存的公式？</span>
            <button id="mathContinue">继续编辑</button>
            <button id="mathDiscard">放弃公式</button>
        </div>
        <div class="row"><button id="mathCancel">取消</button><button id="mathConfirm">插入并保存</button></div>`;
    document.body.append(dialog);
    const source = $("mathSource");
    const decision = $("mathDecision");
    let inline = false;
    function open(isInline) {
        if (dialog.open || dialog.inert) return;
        inline = isInline;
        decision.hidden = true;
        $("mathHeading").textContent = inline ? "追加行内公式" : "在下方插入公式块";
        source.value = "";
        $("mathError").textContent = $("mathPreview").textContent = "";
        dialog.showModal();
        source.focus();
    }
    source.oninput = () => {
        decision.hidden = true;
        $("mathError").textContent = "";
        preview($("mathPreview"), source.value, inline);
    };
    $("mathCancel").onclick = () => {
        if (dialog.inert) return;
        if (!source.value) return dialog.close();
        decision.hidden = false;
        $("mathContinue").focus();
    };
    $("mathContinue").onclick = () => {
        decision.hidden = true;
        source.focus();
    };
    $("mathDiscard").onclick = () => {
        if (!dialog.inert && !decision.hidden) dialog.close();
    };
    dialog.oncancel = event => {
        event.preventDefault();
        if (dialog.inert) return;
        if (decision.hidden) $("mathCancel").click();
        else $("mathContinue").click();
    };
    dialog.onclose = () => {
        if (dialog.open) return;
        source.value = "";
        clearTimeout(previews.get($("mathPreview")));
        $("mathPreview").replaceChildren();
    };
    $("mathConfirm").onclick = async () => {
        if (!dialog.open || dialog.inert) return;
        decision.hidden = true;
        const error = mathError(source.value, inline);
        if (error) {
            $("mathError").textContent = error;
            return;
        }
        dialog.inert = true;
        dialog.setAttribute("aria-busy", "true");
        try {
            if (await save(inline, source.value)) dialog.close();
            else $("mathError").textContent = $("blockError").textContent;
        } catch (error) {
            $("mathError").textContent = String(error);
        } finally {
            dialog.removeAttribute("aria-busy");
            dialog.inert = false;
        }
    };
    dialog.onkeydown = event => {
        if (!event.isComposing && (event.metaKey || event.ctrlKey) && ["Enter","s"].includes(event.key)) {
            event.preventDefault();
            $("mathConfirm").click();
        }
    };
    function button(id, label, click) {
        const el = document.createElement("button");
        el.id = id;
        el.textContent = label;
        el.onclick = click;
        return el;
    }
    const append = button("appendMath", "＋ 行内公式", () => open(true));
    const convertButton = button("convertMath", "选区转公式", convert);
    convertButton.onmousedown = event => event.preventDefault();
    $("formats").append(convertButton, append);
    $("insertTable").after(button("insertMath", "＋ 公式块", () => open(false)));
    return append;
}
