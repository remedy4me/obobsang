// Mirror only the narrow inline operations accepted by Rust. Local nodes
// are immutable. The WebView never serializes rendered HTML into a note.
const marks = new Set(["strong","em","u","s","mark","code"]);
const text = value => ({Type:"NodeText",Data:value});
const noEdit = () => { throw Error("选区含引用、公式或其他受保护内容，请只选择普通文字。"); };

export function basic(node) {
    const marked = node.Type === "NodeTextMark";
    if (!marked && node.Type !== "NodeText") return null;
    const value = marked ? node.TextMarkTextContent : node.Data ?? "";
    if (typeof value !== "string" || node.Children?.length || "ID" in node || node.Properties?.id != null ||
        (marked && "Data" in node) || Object.keys(node).some(k => k.startsWith("TextMark") &&
            !(marked && (k === "TextMarkTextContent" || k === "TextMarkType")))) return null;
    const styles = marked ? String(node.TextMarkType || "").trim().split(/\s+/) : [];
    if (styles.some(s => !marks.has(s)) || new Set(styles).size !== styles.length) return null;
    return {value:value.replaceAll("\r\n","\n"),styles};
}

export function prediction(row) {
    return {path:row.path,id:row.id ?? null,level:row.level || 0,parts:row.nodes.map(node =>
        [node.Type,node.TextMarkType ?? null,basic(node)?.value ?? null])};
}

// Atomic nodes occupy one caret position regardless of their rendered
// label or internal descendants. Empty slots beside them are virtual until
// typed into. Never insert between a span and its paired attribute list.
export function runs(nodes) {
    const result = [];
    let pos = 0;
    function push(item) {
        item.start = pos;
        pos += item.atomic ? 1 : item.value.length;
        item.end = pos;
        result.push(item);
    }
    const gap = index => push({index, gap:true, value:"", styles:[]});
    for (let i = 0; i < nodes.length; i++) {
        const node = nodes[i];
        if (node.Type === "NodeHeadingC8hMarker" && i === 0) continue;
        const ial = nodes[i+1]?.Type === "NodeKramdownSpanIAL" ? nodes[i+1] : null;
        const writable = basic(node);
        if (writable) push({...writable,index:i,node,ial});
        else {
            if (!result.length || result.at(-1).atomic) gap(i);
            push({atomic:true,index:i,node,ial});
        }
        if (ial) i++;
    }
    if (!result.length || result.at(-1).atomic) gap(nodes.length);
    return result;
}

export function point(parts, offset, bias) {
    const includes = p => !p.atomic && offset >= p.start && offset <= p.end;
    return parts.find(p => p.index === bias && includes(p)) ?? parts.find(includes);
}

function span(parts, sel) {
    const {start,end,bias} = sel;
    if (start === end) {
        const item = point(parts,start,bias);
        if (!item) noEdit();
        return [item];
    }
    const selected = parts.filter(p => p.end > start && p.start < end && !p.gap);
    if (!selected.length || selected.some(p => p.atomic)) noEdit();
    return selected;
}

function fragment(part, value, styles = part.styles) {
    const node = {...part.node};
    if (styles.length) {
        delete node.Data;
        Object.assign(node,{Type:"NodeTextMark",TextMarkTextContent:value});
        if (styles.join(" ") !== part.styles.join(" ")) node.TextMarkType = styles.join(" ");
    } else {
        delete node.TextMarkType;
        delete node.TextMarkTextContent;
        Object.assign(node,text(value));
    }
    return part.ial ? [node,part.ial] : [node];
}

export function replace(row, sel, value) {
    if (value.includes("\0") || value.length > 1024 * 1024) throw Error("输入过长或包含空字符。");
    const parts = span(row.runs,sel);
    const nodes = [...row.nodes], edits = [];
    for (const part of parts) {
        const {index} = part;
        const before = part.value.slice(0,Math.max(0,sel.start - part.start));
        const after = part.value.slice(sel.end - part.start);
        const next = before + (part === parts[0] ? value : "") + after;
        if (part.gap) {
            nodes.splice(index,0,text(next));
            edits.push(row.nodes.length
                ? {kind:"insert_inline",parent:row.path,index,text:next}
                : {kind:"text",path:row.path,text:next});
        } else if (next !== part.value) {
            const field = part.styles.length ? "TextMarkTextContent" : "Data";
            nodes[index] = {...part.node,[field]:next};
            edits.push({kind:"text",path:[...row.path,index],text:next});
        }
    }
    return {nodes,edits,offset:sel.start+value.length,bias:parts[0].index};
}

export function format(row,sel,style) {
    if (!marks.has(style) && style !== "clear") noEdit();
    if (sel.start === sel.end) throw Error("请先选择文字。");
    const parts = span(row.runs,sel);
    const a = parts[0], b = parts.at(-1);
    const remove = parts.every(p => !p.value || p.styles.includes(style));
    const edit = {kind:"format_range",parent:row.path,first:a.index,start:sel.start-a.start,
        last:b.index,end:sel.end-b.start,style};
    const nodes = row.nodes.slice(0,a.index);
    for (const p of parts) {
        const l = Math.max(0,sel.start-p.start), r = Math.min(p.value.length,sel.end-p.start);
        const styles = style === "clear" ? [] : remove ? p.styles.filter(s => s !== style)
            : [...new Set([...p.styles,style])];
        if (r === l || styles.join(" ") === p.styles.join(" ")) {
            nodes.push(p.node);
            if (p.ial) nodes.push(p.ial);
            continue;
        }
        if (l) nodes.push(...fragment(p,p.value.slice(0,l)));
        nodes.push(...fragment(p,p.value.slice(l,r),styles));
        if (r < p.value.length) nodes.push(...fragment(p,p.value.slice(r)));
    }
    return {nodes:nodes.concat(row.nodes.slice(b.index+1+Number(!!b.ial))),edits:[edit],offset:sel.end};
}

export function split(row, sel) {
    const {path} = row;
    const selected = span(row.runs,sel);
    let nodes = row.nodes, offset = sel.start, bias = selected[0].index;
    const edits = [];
    if (sel.end !== sel.start || selected[0].gap && nodes.length) {
        const cleared = replace(row,sel,"");
        nodes = cleared.nodes;
        edits.push(...cleared.edits);
    }
    const part = point(runs(nodes),offset,bias);
    if (!part) noEdit();
    const at = offset-part.start;
    edits.push({kind:path.length === 1 ? "split_block" : "split_nested",
        path:nodes.length ? [...path,part.index] : path,offset:at});
    if (!nodes.length) return {nodes:[],right:[],edits};
    const tail = part.index + 1 + Number(!!part.ial);
    if (!at || at === part.value.length) {
        const cut = at ? tail : part.index;
        return {nodes:nodes.slice(0,cut),right:nodes.slice(cut),edits};
    }
    return {nodes:nodes.slice(0,part.index).concat(fragment(part,part.value.slice(0,at))),
        right:fragment(part,part.value.slice(at)).concat(nodes.slice(tail)),edits};
}

export function join(left,right) {
    if (!left || !right || right.type !== "NodeParagraph" ||
        right.path.length === 1 && left.type !== "NodeParagraph" ||
        left.path.length !== right.path.length || left.path.at(-1)+1 !== right.path.at(-1) ||
        left.path.slice(0,-1).some((v,i) => v!==right.path[i])) throw Error("只能合并同一容器中的相邻段落。");
    if (right.protected) throw Error("后段有书签或独立属性，请保留该段。");
    const edits = [right.path.length === 1 ? {kind:"join_previous",index:right.path[0]} : {kind:"join_nested",path:right.path}];
    return {nodes:left.nodes.concat(right.nodes),edits,offset:left.runs.at(-1).end};
}
