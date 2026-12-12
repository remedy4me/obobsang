// Draft operations on consecutive, physically adjacent sibling blocks.
// Model coordinates count UTF-16 code units and one per protected atom.
import {format,join,point,replace,runs,split} from "./live-model.js";

export function siblings(rows) {
    if (rows.some(row=>row.source)) throw Error("跨段选区不能覆盖代码块或公式块。");
    if (!rows.length || rows.length>256) throw Error("一次最多选择 256 段。");
    const first = rows[0].path;
    for (const [i,row] of rows.entries()) {
        if (first.length!==row.path.length || row.path.at(-1)!==first.at(-1)+i ||
            first.slice(0,-1).some((v,j)=>row.path[j]!==v)) throw Error("请只选择同一容器内连续的段落或标题。");
    }
}

// Preserve existing attribute, ID and incoming-reference checks. Remove
// wrappers right-to-left to keep the same native paths during the batch.
export function flattened(rows,sel) {
    siblings(rows);
    if (rows.length === 1) return {row:rows[0],sel,edits:[]};
    if (rows.some(r=>!r.id&&!r.created)) throw Error("某段没有独立块 ID，不能合并。");
    if (rows.some(r=>r.hasTags)) throw Error("标签所在段落不能跨段替换。");
    const edits=[];
    for (let i=rows.length-1;i>0;i--) edits.push(...join(rows[i-1],rows[i]).edits);
    const nodes = rows.flatMap(r=>r.nodes);
    const end = rows.slice(0,-1).reduce((n,r)=>n+r.runs.at(-1).end,sel.end);
    return {row:{...rows[0],nodes,runs:runs(nodes)},sel:{...sel,end},edits};
}

export function styledRange(rows,sel,style) {
    siblings(rows);
    const edits=[];
    const after=rows.map((row,i)=>{
        const start = i ? 0 : sel.start;
        const end = i===rows.length-1 ? sel.end : row.runs.at(-1).end;
        if (start===end) return {row,nodes:row.nodes};
        const styled=format(row,{start,end},style);
        edits.push(...styled.edits);
        return {row,nodes:styled.nodes};
    });
    if (!edits.length) throw Error("请先选择文字。");
    return {edits,after,offset:sel.end};
}

export function inline(part) {
    const {text,style}=part;
    if (!style) return {Type:"NodeText",Data:text};
    const node={Type:"NodeTextMark",TextMarkType:style};
    if (style==="inline-math") node.TextMarkInlineMathContent=text;
    else node.TextMarkTextContent=text;
    if (style==="block-ref") {
        node.TextMarkBlockRefID=part.target;
        node.TextMarkBlockRefSubtype=part.subtype;
    }
    if (style==="a") {
        node.TextMarkAHref=part.href;
        if (part.title) node.TextMarkATitle=part.title;
    }
    return node;
}

export function richRange(rows,selection,input,newRow) {
    const flat=flattened(rows,selection), edits=flat.edits;
    let {row,sel}=flat;
    if (sel.start!==sel.end) {
        const erased=replace(row,sel,"");
        edits.push(...erased.edits);
        row={...row,nodes:erased.nodes,runs:runs(erased.nodes)};
        sel={start:erased.offset,end:erased.offset,bias:erased.bias};
    }
    const part=point(row.runs,sel.start,sel.bias);
    if (!part) throw Error("无法在该位置插入富文本。");
    const index=part.index, offset=part.gap ? null : sel.start-part.start;
    const {nodes:left,right}=part.gap ?
        {nodes:row.nodes.slice(0,index),right:row.nodes.slice(index)} : split(row,sel);
    const blocks=[...input];
    if (!blocks.length) throw Error("剪贴板为空。");
    // A pasted heading can promote a blank paragraph. In existing prose
    // keep the surrounding text outside the heading and retain the old ID.
    if (blocks[0].level && (row.type!=="NodeParagraph" ||
        row.nodes.some(n=>n.Type!=="NodeText" || n.Data))) blocks.unshift({level:0,parts:[]});
    if (blocks.at(-1).level && right.some(n=>n.Type!=="NodeText" || n.Data)) blocks.push({level:0,parts:[]});
    if (blocks.length>256) throw Error("富文本粘贴最多 256 段。");
    if (blocks.length>1 && row.hasTags) throw Error("标签所在段落暂不支持跨段粘贴。");
    if (!row.id && !row.created) throw Error("目标段落没有独立块 ID。");
    edits.push({kind:"paste_rich",insertion:{path:row.path,index,offset,blocks}});
    const after=blocks.map((block,i)=>{
        const level = block.level || (!i && row.level) || 0;
        const nodes=block.parts.map(inline);
        const target=i ? newRow(i,level) : rows[0];
        return {row:target,level,nodes:i ? nodes : left.concat(nodes)};
    });
    const tail=after.at(-1);
    const caret=runs(tail.nodes).at(-1).end;
    tail.nodes=tail.nodes.concat(right);
    return {edits,after,offset:caret};
}
