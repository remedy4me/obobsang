import { inlineLeaf } from "./inline-edit.js";

const formats = [
    ["strong","加粗","b"], ["em","斜体","i"], ["u","下划线","u"],
    ["s","删除线"], ["mark","高亮"], ["code","代码"], ["clear","清除格式","\\"]
];
const limit = 500;
const editable = node => ["NodeParagraph", "NodeHeading"].includes(node?.Type);
const isIAL = node => node?.Type === "NodeKramdownSpanIAL";
const object = value => value != null && typeof value === "object" && !Array.isArray(value);

function create(tag, id, text) {
    const node = document.createElement(tag);
    if (id) node.id = id;
    if (text != null) node.textContent = text;
    return node;
}

// Mirror changes() without modifying the inspector's snapshot. Only map
// drafts by path; there is no need to clone an entire document to preview it.
function drafts(edits) {
    const text = new Map(), levels = new Map(), tags = new Map(), notes = [];
    for (const edit of edits) {
        if (edit.kind === "text") text.set(edit.path.join("."), edit.text);
        if (edit.kind === "math") text.set(edit.edit.path.join("."), edit.edit.source);
        if (edit.kind === "heading") levels.set(edit.index, edit.level);
        if (edit.kind === "tag") tags.set(edit.index, edit.label.trim().replace(/^#+|#+$/g, ""));
        if (edit.kind === "bookmark") {
            const target = edit.index == null ? "文档" : "第 " + (edit.index + 1) + " 块";
            notes.push(target + (edit.label.trim() ? "书签「" + edit.label + "」" : "将移除书签"));
        }
    }
    if (edits.length) notes.unshift("设置格式时一起保存当前草稿");
    return {text, levels, tags, notes};
}

function paired(nodes, i) {
    const ial = nodes[i + 1];
    return isIAL(ial) && object(nodes[i].Properties) && !isIAL(nodes[i + 2])
        && !("ID" in ial) && ial.Properties?.id === undefined
        && (ial.Children == null || (Array.isArray(ial.Children) && !ial.Children.length))
        && typeof ial.Data === "string" && ial.Data.startsWith("{:") && ial.Data.endsWith("}");
}

function fragment(node, parent, draft, invalidPair) {
    const leaf = inlineLeaf(node, parent);
    const value = draft ?? leaf.value ?? "";
    if (!invalidPair && ["NodeText", "NodeTextMark"].includes(node.Type) && leaf.basic
        && (node.Properties == null || object(node.Properties)) && typeof value === "string") {
        return {value, styles:leaf.plain ? "" : leaf.label};
    }
    const marks = String(node.TextMarkType || "").split(/\s+/);
    if (marks.includes("tag")) return {value:"#" + value + "#", special:"标签"};
    const special = invalidPair || isIAL(node) ? "异常行内属性"
        : node.Type === "NodeImage" ? "图片"
        : marks.includes("inline-math") ? "公式"
        : marks.includes("a") || node.Type === "NodeLink" ? "链接"
        : marks.includes("block-ref") ? "块引用" : "特殊内容";
    return {value:typeof value === "string" && value && !isIAL(node) ? value : "〔" + special + "〕", special};
}

function preview(text, blocks, index, draft, parent) {
    let lo = index, hi = index + 1;
    while (lo > 0 && editable(blocks[lo - 1])) lo--;
    while (hi < blocks.length && editable(blocks[hi])) hi++;
    const start = Math.max(lo, Math.min(index - Math.floor(limit / 2), hi - limit));
    const stop = Math.min(hi, start + limit);
    const fragments = [], offsets = new Map();
    let length = 0;
    offsets.set(text, 0);
    for (let i = start; i < stop; i++) {
        const block = blocks[i];
        const row = create("div");
        row.className = "multi-block-row";
        row.dataset.index = i;
        row.dataset.level = draft.levels.get(i) ?? block.HeadingLevel ?? 0;
        row.dataset.number = i + 1;
        if (i === index) row.setAttribute("aria-current", "true");
        offsets.set(row, length);
        const key = [...parent,i].join(".");
        const nodes = draft.text.has(key)
            ? [{Type:"NodeText", Data:draft.text.get(key)}] : [...(block.Children || [])];
        if (draft.tags.has(i)) nodes.push({Type:"NodeTextMark", TextMarkType:"tag", TextMarkTextContent:draft.tags.get(i)});
        for (let j = 0; j < nodes.length; j++) {
            if (!j && block.Type === "NodeHeading" && nodes[j].Type === "NodeHeadingC8hMarker") continue;
            const pair = paired(nodes, j);
            const path = [i, j];
            const part = fragment(nodes[j], block, draft.text.get(key + "." + j), isIAL(nodes[j + 1]) && !pair);
            if (pair) j++;
            const value = part.value.replace(/\r\n?/g, "\n");
            if (!value) continue;
            const span = create("span", null, value);
            span.dataset.index = path[1];
            if (part.styles) span.dataset.styles = part.styles;
            if (part.special) {
                span.dataset.special = part.special;
                span.title = part.special + "不能设置格式";
            }
            row.append(span);
            offsets.set(span, length);
            fragments.push({path, start:length, end:length + value.length, special:part.special});
            length += value.length;
            offsets.set(span.firstChild, length - value.length);
        }
        text.append(row);
    }
    // DOM endpoints may be on a text node, a span, a row or the root.
    // Only text nodes count; visual line breaks and row numbers do not.
    function point(node, offset) {
        if (!offsets.has(node)) return null;
        if (node.nodeType === 3) {
            if (offset > 0 && /[\uD800-\uDBFF]/.test(node.data[offset - 1]) &&
                /[\uDC00-\uDFFF]/.test(node.data[offset])) return null;
            return offsets.get(node) + offset;
        }
        if (offset === 0) return offsets.get(node);
        const previous = node.childNodes[offset - 1];
        return offsets.get(previous) + previous.textContent.length;
    }
    function read() {
        const selection = window.getSelection();
        if (!selection?.rangeCount || selection.isCollapsed) return {};
        const range = selection.getRangeAt(0);
        const a = point(range.startContainer, range.startOffset);
        const b = point(range.endContainer, range.endOffset);
        if (a == null || b == null) return {error:"请在预览区内选择完整的文字。"};
        if (a >= b) return {};
        const first = fragments.find(f => f.end > a);
        const last = fragments.findLast(f => f.start < b);
        const blocked = fragments.find(f => f.special && f.end > a && f.start < b);
        if (blocked) return {error:"选区包含" + blocked.special + "，请缩小范围后重试。"};
        if (!first || !last) return {};
        return {edit:{kind:"format_blocks", first:first.path, start:a - first.start,
            last:last.path, end:b - last.start}};
    }
    return {read, start, stop, clipped:lo < start || hi > stop};
}

export function openMultiBlock({doc, index, parent = [], edits = [], apply}) {
    const blocks = parent.reduce((node,i) => node.Children[i],doc).Children;
    if (!editable(blocks?.[index])) {
        document.getElementById("blockError").textContent = "请先选择段落或标题。";
        return;
    }
    if (document.getElementById("multiBlockDialog")) return;
    const dialog = create("dialog","multiBlockDialog");
    dialog.setAttribute("aria-labelledby","multiBlockHeading");
    const header = create("div");
    header.className = "row";
    const cancel = create("button","multiBlockCancel","取消");
    header.append(create("h3","multiBlockHeading","跨段设置格式"), cancel);
    const draft = drafts(edits);
    const text = create("div","multiBlockText");
    text.tabIndex = 0;
    text.setAttribute("aria-label","拖选要设置格式的文字");
    const view = preview(text, blocks, index, draft, parent);
    const range = (parent.length ? "当前容器内 · " : "") + "第 " + (view.start + 1) + " 至 " + view.stop + " 块";
    const info = create("div","multiBlockScope", range + (view.clipped
        ? " · 每次最多显示 500 块，返回编辑器选择其他块可切换范围。" : " · 连续的段落和标题"));
    const toolbar = create("div","multiBlockFormats");
    const all = create("button","multiBlockSelectAll",view.clipped ? "全选当前范围" : "全选连续组");
    all.title = "Ctrl / ⌘ + A";
    const status = create("div","multiBlockStatus");
    status.setAttribute("role","status");
    const error = create("div","multiBlockError");
    error.setAttribute("role","alert");
    dialog.append(header, info);
    if (draft.notes.length) dialog.append(create("div","multiBlockDraft",draft.notes.join(" · ")));
    dialog.append(toolbar, text, status, error);
    const buttons = new Map();
    let busy = false, composing = false;
    function refresh() {
        if (busy || !dialog.open) return;
        const {edit, error:invalid} = view.read();
        for (const button of buttons.values()) button.disabled = !edit;
        status.textContent = invalid || (edit ? "已选第 " + (edit.first[0] + 1) +
            (edit.first[0] !== edit.last[0] ? " 至 " + (edit.last[0] + 1) : "") + " 块的文字"
            : "拖选文字后点选格式，也可用 Ctrl / ⌘ + A 全选。");
        status.dataset.invalid = String(!!invalid);
        return edit;
    }
    function selectAll() {
        if (busy || composing) return;
        text.focus({preventScroll:true});
        const selection = window.getSelection();
        const range = document.createRange();
        range.selectNodeContents(text);
        selection.removeAllRanges();
        selection.addRange(range);
        refresh();
    }
    async function submit(style) {
        if (busy || composing) return;
        const edit = refresh();
        if (!edit) return;
        busy = true;
        dialog.setAttribute("aria-busy","true");
        error.textContent = "";
        cancel.disabled = all.disabled = true;
        for (const button of buttons.values()) button.disabled = true;
        try {
            const first = [...parent,...edit.first], last = [...parent,...edit.last];
            const next = parent.length ? first.slice(0,-1) : first[0];
            if (await apply({...edit, first, last, style}, next)) dialog.close();
            else error.textContent = document.getElementById("blockError")?.textContent || "保存失败，请重试。";
        } catch (reason) {
            error.textContent = String(reason);
        } finally {
            busy = false;
            dialog.setAttribute("aria-busy","false");
            cancel.disabled = all.disabled = false;
            refresh();
        }
    }
    toolbar.append(all);
    all.onclick = selectAll;
    for (const [style, label, key] of formats) {
        const button = create("button", null, label);
        button.dataset.style = style;
        if (key) button.title = "Ctrl / ⌘ + " + key.toUpperCase();
        button.onclick = () => submit(style);
        buttons.set(style, button);
        toolbar.append(button);
    }
    // Keep native selection while clicking the toolbar in WebKit.
    toolbar.onmousedown = event => event.preventDefault();
    dialog.oncompositionstart = () => { composing = true; };
    dialog.oncompositionend = () => { composing = false; };
    dialog.onkeydown = event => {
        if (composing || event.isComposing || event.keyCode === 229 || event.altKey || event.shiftKey ||
            !(event.ctrlKey || event.metaKey)) return;
        const key = event.key.toLowerCase();
        const format = formats.find(([, , shortcut]) => shortcut === key);
        if (key !== "a" && !format) return;
        event.preventDefault();
        event.stopPropagation();
        if (key === "a") selectAll();
        else if (!event.repeat) submit(format[0]);
    };
    cancel.onclick = () => { if (!busy) dialog.close(); };
    dialog.oncancel = event => { if (busy || composing) event.preventDefault(); };
    dialog.onclose = () => {
        document.removeEventListener("selectionchange", refresh);
        dialog.remove();
    };
    document.body.append(dialog);
    dialog.showModal();
    text.focus({preventScroll:true});
    text.children[index - view.start].scrollIntoView({block:"center"});
    document.addEventListener("selectionchange", refresh);
    refresh();
}
