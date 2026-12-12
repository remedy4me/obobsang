import {objectValue} from "./live-object.js";
import {point,runs} from "./live-model.js";
import {prepare} from "./live-session.js";

const selection = () => window.getSelection();
const inside = (node, parent) => node === parent || parent.contains(node);
const segmenter = typeof Intl.Segmenter === "function" && new Intl.Segmenter(undefined,{granularity:"grapheme"});

export function step(row,offset,forward) {
    const part = row.runs.find(p => forward ? p.start <= offset && p.end > offset : p.start < offset && p.end >= offset);
    if (!part) return offset;
    if (part.atomic) return forward ? part.end : part.start;
    const i = offset-part.start;
    const token = segmenter && segmenter.segment(part.value).containing(i-Number(!forward));
    if (token) return part.start + token.index + (forward ? token.segment.length : 0);
    const size = forward ? part.value.codePointAt(i) > 65535 : /[\uDC00-\uDFFF]/.test(part.value[i-1]);
    return offset + (forward ? 1 : -1)*(size ? 2 : 1);
}

// Preserve the original DOM of links, images, rendered math and other
// protected items, including their event handlers and lazy-load observers.
export function capture(row,atoms,nodes=row.nodes) {
    if (row.captured) return;
    for (const part of nodes === row.nodes ? prepare(row).runs : runs(nodes)) {
        if (part.atomic) atoms.set(part.node,row.host.childNodes[part.index]);
    }
    row.captured = true;
}

// Do not remount media, formula renderers or reference buttons on every
// keystroke. Only text data changes when the inline shape is unchanged.
export function patch(row,atoms,oldNodes) {
    const old = runs(oldNodes);
    if (!row.painted || old.length !== row.runs.length || old.length !== row.host.childNodes.length ||
        old.some((p,i) => {
            const next = row.runs[i];
            return p.index !== next.index || p.atomic !== next.atomic ||
                (p.atomic ? p.node !== next.node : p.styles.join(" ") !== next.styles.join(" "));
        })) return paint(row,atoms);
    for (const [i,p] of row.runs.entries()) {
        if (p.atomic || old[i].value === p.value) continue;
        const span = row.host.childNodes[i];
        let text = span;
        while (text.firstChild) text = text.firstChild;
        if (text.nodeType !== Node.TEXT_NODE) return paint(row,atoms);
        text.data = p.value;
        span.classList.toggle("liveGap",!p.value);
    }
}

export function paint(row,atoms) {
    const children = [];
    for (const part of prepare(row).runs) {
        const span = document.createElement("span");
        span.dataset.liveRun = part.index;
        if (part.atomic) {
            span.contentEditable = "false";
            span.className = "liveToken";
            const object=objectValue(part);
            if (object) {
                span.dataset.object=object.kind;
                span.title=object.kind==="reference" ? "点击修改引用，Ctrl / ⌘ 点击跳转" :
                    object.kind==="tag" ? "点击修改标签" : object.kind==="formula" ? "点击修改公式" : "点击修改链接 · "+object.href;
            }
            const token = atoms.get(part.node);
            if (token) span.append(token);
            else span.textContent = "〔只读片段〕";
        } else {
            let inner = span;
            // Only the six whitelisted tags returned by basic().
            for (const style of part.styles) {
                const tag = document.createElement(style);
                inner.append(tag);
                inner = tag;
            }
            if (!part.value) span.className = "liveGap";
            inner.append(document.createTextNode(part.value));
        }
        children.push(span);
    }
    row.host.replaceChildren(...children);
    row.painted = true;
    row.host.classList.add("liveLine");
}

export function endpoint(row,node,offset) {
    if (!node || !inside(node,row.host)) throw Error("请在同一个段落内选择文字。");
    if (node === row.host) {
        const i = row.painted ? offset : row.runs.findIndex(p => p.index >= offset);
        const part = row.runs[i];
        return {pos:part?.start ?? row.runs.at(-1).end,bias:part?.index};
    }
    for (const [i,p] of row.runs.entries()) {
        if (!row.painted && p.gap) continue;
        const span = row.host.childNodes[row.painted ? i : p.index];
        if (!span || !inside(node,span)) continue;
        if (p.atomic) throw Error("此片段受保护，请在相邻的文字区域编辑。");
        const prefix = document.createRange();
        prefix.selectNodeContents(span);
        prefix.setEnd(node,offset);
        return {pos:p.start + Math.min(prefix.toString().length,p.value.length),bias:p.index};
    }
    throw Error("请重新放置光标。");
}

export function read(row) {
    const current = selection();
    if (!current?.rangeCount) throw Error("请先在正文放置光标。");
    const range = current.getRangeAt(0);
    const a = endpoint(row,range.startContainer,range.startOffset);
    const b = endpoint(row,range.endContainer,range.endOffset);
    return {start:a.pos,end:b.pos,bias:a.bias};
}

export function clickPoint(row,event) {
    prepare(row);
    const {clientX:x,clientY:y} = event;
    const range = document.caretRangeFromPoint?.(x,y);
    const where = range ? {offsetNode:range.startContainer,offset:range.startOffset} : document.caretPositionFromPoint?.(x,y);
    if (where && inside(where.offsetNode,row.host)) {
        try {
            const {pos,bias} = endpoint(row,where.offsetNode,where.offset);
            return {offset:pos,bias};
        } catch { /* A click on a token itself does not select its internals. */ }
    }
    return {offset:row.runs.at(-1).end};
}

export function place(row,offset,bias,end=offset) {
    function locate(at,hint) {
        const pos = Math.max(0,Math.min(row.runs.at(-1).end,at));
        const p = point(row.runs,pos,hint);
        if (!p) throw Error("光标位置无效。");
        let el = row.host.childNodes[row.runs.indexOf(p)];
        while (el.firstChild) el = el.firstChild;
        return [el,pos-p.start];
    }
    row.host.focus({preventScroll:true});
    const range = document.createRange();
    range.setStart(...locate(offset,bias));
    range.setEnd(...locate(end,end === offset ? bias : undefined));
    selection().removeAllRanges();
    selection().addRange(range);
    const bounds = range.getBoundingClientRect();
    const reader = document.getElementById("reader");
    const box = reader.getBoundingClientRect();
    const target = bounds.height ? bounds : row.host.getBoundingClientRect();
    if (target.bottom > box.bottom-8) reader.scrollTop += target.bottom - box.bottom + 12;
    else if (target.top < box.top+8) reader.scrollTop += target.top - box.top - 12;
}

export function atEdge(row,forward) {
    const current = selection();
    if (!current?.isCollapsed || !current.rangeCount) return false;
    const caret = current.getRangeAt(0).getBoundingClientRect();
    if (!caret.height) return true;
    const host = row.host.getBoundingClientRect();
    return (forward ? host.bottom-caret.bottom : caret.top-host.top) < caret.height;
}
