// Draft operations on consecutive rows. Only siblings may merge.
// Model coordinates count UTF-16 code units and one per protected atom.
import {continuous} from "./live-continuity.js";
import {slash} from "./live-slash.js";
import {format,join,point,replace,runs,split} from "./live-model.js";

export function siblings(rows) {
    if (continuous(rows)) throw Error("只能合并同一容器中的相邻段落。");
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

function segments(rows,sel) {
    const cross=continuous(rows);
    return rows.map((row,i)=>{
        const start=i ? 0 : sel.start;
        const end=i===rows.length-1 ? sel.end : row.runs.at(-1).end;
        if (start<0 || start>end || end>row.runs.at(-1).end) throw Error("选区已变化。");
        if (cross && [start,end].some(pos=>row.runs.some(p=>p.start<pos && pos<p.end &&
            /[\uDC00-\uDFFF]/.test(p.value[pos-p.start])))) throw Error("选区边界不能拆开字符。");
        if (cross && row.runs.some(p=>p.start<end && p.end>start &&
            (p.atomic || p.ial || p.node?.Properties || Object.keys(p.node??{}).some(k=>
                !["Data","Type","TextMarkType","TextMarkTextContent"].includes(k)))))
            throw Error("选区含受保护片段或扩展属性，请缩小选区。");
        return {row,start,end,bias:i ? undefined : sel.bias};
    });
}

export function styledRange(rows,sel,style) {
    const lines=segments(rows,sel), edits=[];
    // Across a mixed selection, add a missing mark everywhere. Toggle
    // it off only if all selected text already has the mark.
    const marked=({row,start,end})=>row.runs.every(p=>p.end<=start || p.start>=end ||
        (!p.atomic && (!p.value || p.styles.includes(style))));
    const remove=lines.every(line=>line.start===line.end || marked(line));
    const after=lines.map(line=>{
        const {row,start,end}=line;
        if (start===end || !remove && marked(line)) return {row,nodes:row.nodes};
        const styled=format(row,{start,end},style);
        edits.push(...styled.edits);
        return {row,nodes:styled.nodes};
    });
    if (!edits.length) throw Error("请先选择文字。");
    return {edits,after,offset:sel.end};
}

export function levelRange(rows,sel,level) {
    continuous(rows);
    const edits=[];
    const after=rows.map((row,i)=>{
        if (row.level===level || (rows.length>1 && (i===0 && sel.start===row.runs.at(-1).end ||
            i===rows.length-1 && !sel.end))) return {row,nodes:row.nodes};
        const result=slash(row,{start:0,end:0},level ? "h"+level : "paragraph");
        edits.push(...result.edits);
        return result.after[0];
    });
    return {edits,after,offset:sel.end};
}

// Cross-container edits have a strict one-to-one mapping. Never delete a
// wrapper, duplicate an ID or move unselected text into another list item.
export function distributed(rows,sel,values,rich=false) {
    if (values.length>rows.length || !values.length) throw Error("跨层替换每段对应一行，请检查行数。");
    const edits=[];
    let focus,offset,bias;
    const after=segments(rows,sel).map(({row,start,end,bias:hint},i)=>{
        const range={start,end,bias:hint};
        const value=values[i];
        let result;
        if (rich && value?.parts.some(p=>p.text)) {
            result=richRange([row],range,[{...value,level:0}]);
        } else {
            const text=rich ? "" : value ?? "";
            result=start===end && !text ? {edits:[],nodes:row.nodes,offset:start} : replace(row,range,text);
        }
        edits.push(...result.edits);
        if (i===values.length-1) {
            focus=row;
            offset=result.offset;
            bias=result.bias;
        }
        return {row,nodes:result.after?.[0].nodes ?? result.nodes};
    });
    if (!edits.length) throw Error("选区内没有需要替换的文字。");
    return {edits,after,focus,offset,bias};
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
