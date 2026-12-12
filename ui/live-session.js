import {sourceChange,sourcePrediction,storedSource} from "./live-source-model.js";
import {slash} from "./live-slash.js";
import {objectChange} from "./live-object.js";
import {ancestry,bindContainer,describe,indexContainers,outline,spliceRows} from "./live-outline.js";
import {format, join, prediction, replace, runs, split} from "./live-model.js";

import {crossing} from "./live-continuity.js";
import {distributed,levelRange,flattened,richRange,styledRange} from "./live-range.js";

const containers = new Set(["NodeDocument","NodeList","NodeListItem","NodeBlockquote","NodeSuperBlock","NodeCallout"]);
const isTag = n => String(n.TextMarkType||"").split(/\s+/).includes("tag");
const basicBlock = node => ["NodeParagraph","NodeHeading"].includes(node.Type);
const same = (a,b) => a.length === b.length && a.every((v,i) => v === b[i]);
const fresh = (path,host) => ({type:"NodeParagraph",path,host,nodes:[],runs:runs([]),created:true,captured:true});

// Paths include the real marker/attribute slots. The rendered order alone
// cannot distinguish two adjacent list items or separate super blocks.
export function collectRows(doc, hosts) {
    const rows = [], byNode=new WeakMap();
    function walk(parent,path) {
        if (!containers.has(parent.Type) || parent.Properties?.fold === "1" || path.length > 62) return;
        for (const [i,node] of (parent.Children || []).entries()) {
            if ((parent.Type === "NodeList") !== (node.Type === "NodeListItem")) continue;
            if (!basicBlock(node)) {
                const source=storedSource(node,[...path,i],hosts.get(node));
                if (source) {rows.push(source);byNode.set(node,source);}
                else if (node.ID) walk(node,[...path,i]);
                continue;
            }
            if (node.Type==="NodeHeading" && (!Number.isInteger(node.HeadingLevel) ||
                node.HeadingLevel<1 || node.HeadingLevel>6)) continue;
            const host = hosts.get(node), nodes = node.Children ?? [];
            if (!host || !Array.isArray(nodes) || node.Properties?.fold === "1" || !nodes.length && node.Data ||
                nodes.some(n => n.Type === "NodeKramdownBlockIAL" || basicBlock(n))) continue;
            const extra = Object.keys(node).some(k => !["Type","ID","Properties","Children"].includes(k)
                && !(node.Type==="NodeHeading" && k==="HeadingLevel")) ||
                Object.keys(node.Properties ?? {}).some(k => !["id","updated"].includes(k));
            rows.push({host,path:[...path,i],type:node.Type,id:node.ID,nodes,protected:extra,
                hiddenHeading:node.Properties?.["heading-fold"]==="1",
                legacyHeading:Object.keys(node).some(k=>k.startsWith("Heading") && (k!=="HeadingLevel" || node.Type!=="NodeHeading")),
                level:node.Type==="NodeHeading" ? node.HeadingLevel : 0,
                hasTags:!!node.Properties?.["custom-sy-tag-created"] ||
                    nodes.some(isTag)});
            byNode.set(node,rows.at(-1));
        }
    }
    walk(doc,[]);
    indexContainers(doc,hosts,byNode);
    return rows;
}

export function prepare(row) {
    row.runs ??= runs(row.nodes);
    return row;
}

function requireId(row) {
    if (!row?.id && !row?.created) throw Error("此段没有独立块 ID，不能拆分或合并。");
}

function splitLines(row, selection, lines, makeHost) {
    const out = [], edits = [];
    let current = row, sel = selection;
    for (const [i,line] of lines.entries()) {
        if (line || lines.length === 1) {
            const result = replace(current,sel,line);
            current = {...current,nodes:result.nodes,runs:runs(result.nodes)};
            edits.push(...result.edits);
            sel = {start:result.offset,end:result.offset,bias:result.bias};
        }
        if (i < lines.length-1) {
            requireId(current);
            const result = split(current,sel);
            out.push(result.nodes);
            edits.push(...result.edits);
            const path = [...current.path];
            path[path.length-1]++;
            current = {...fresh(path,null),nodes:result.right,runs:runs(result.right)};
            sel = {start:0,end:0};
        }
    }
    out.push(current.nodes);
    const after = out.map((nodes,i) => {
        const path = [...row.path];
        path[path.length-1] += i;
        return {row:i ? fresh(path,makeHost()) : row,nodes};
    });
    return {after,edits,offset:sel.end,bias:sel.bias};
}

// Frames retain immutable leaf arrays only for the changed blocks. Text input
// coalesces until the next save starts. Never rewrite an in-flight operation.
export function session(rows, {makeHost,render,changed,makeScope,bindScope}) {
    let pending = [], redo = [], sent = 0;
    // Only tags present without association dates on initial load are safe
    // to move out of a wrapper when joining. New ones get dates on save.
    const undated = new WeakSet();
    for (const row of rows) if (row.hasTags && !row.protected) {
        for (const node of row.nodes) if (isTag(node)) undated.add(node);
    }
    function apply(frame, forward) {
        const [from,to,point] = forward ? [frame.before,frame.after,frame.end] : [frame.after,frame.before,frame.start];
        const at = rows.indexOf(from[0].row);
        const delta = to.length - from.length;
        if (frame.layout) frame.layout(forward);
        else if (delta) {
            const base = from[0].row.path;
            const depth = base.length-1;
            for (let j = at+from.length;j < rows.length;j++) {
                const row = rows[j];
                if (!same(row.path.slice(0,depth),base.slice(0,depth))) break;
                row.path = [...row.path];
                row.path[depth] += delta;
            }
        }
        if (delta || to.some((x,i)=>x.row!==from[i]?.row)) {
            if (!frame.layout) spliceRows(from,to);
            rows.splice(at,from.length,...to.map(item => item.row));
        }
        for (const {row,nodes,level} of to) {
            if (!row.source && level!==undefined) {
                row.level=level;
                row.type=level ? "NodeHeading" : "NodeParagraph";
            }
            if (row.nodes!==nodes) row.hasTags=nodes.some(isTag);
            row.nodes = nodes;
            row.runs = runs(nodes);
        }
        render(from,to,point);
        changed();
    }
    function submit(before, result, sel, coalesce) {
        if (!result.edits.length) return false;
        if (before.length>1 && pending.slice(sent).reduce((n,f)=>n+f.edits.length,result.edits.length)>4096)
            throw Error("本批操作过多，请先保存或缩小选区。");
        if (before.some(row=>row.source) && result.edits.some(edit=>edit.kind!=="source_block"))
            throw Error("请在源码编辑器里修改代码或公式。");
        const row = before[0];
        const after = result.after ?? [{row,nodes:result.nodes}];
        const frame = {
            layout:result.layout,inserted:result.inserted,
            before:before.map(row => ({row,nodes:row.nodes,level:row.level || 0})),after,edits:result.edits,
            start:{row:sel.first ?? before.at(-1),path:(sel.first ?? before.at(-1)).path,offset:sel.start,bias:sel.bias},
            scope:before.length>1 && crossing(before),
            end:{row:result.focus ?? after.at(-1).row,offset:result.offset,bias:result.bias}
        };
        const last = pending.length > sent && pending.at(-1);
        if (coalesce && last?.typing && last.end.row === row && last.edits.length === 1 &&
            frame.edits.length === 1 && ["text","source_block"].includes(frame.edits[0].kind) &&
            last.edits[0].kind === frame.edits[0].kind && same(last.edits[0].path,frame.edits[0].path)) {
            frame.before = last.before;
            frame.start = last.start;
            pending.pop();
        }
        frame.typing = coalesce;
        pending.push(frame);
        redo = [];
        apply(frame,true);
        return true;
    }
    function type(row,sel,value,multiline = false,typingStyles = []) {
        const lines = multiline ? value.replace(/\r\n?/g,"\n").split("\n",257) : [value];
        if (lines.length > 256 || value.length > 1048576) throw Error("单次粘贴最多 256 行、100 万字符。");
        const result = splitLines(row,sel,lines,makeHost);
        // Applying an armed style to the first typed candidate uses the
        // same range commands as formatting already-selected text.
        if (typingStyles.length && lines.length === 1 && value && sel.start === sel.end) {
            const after = result.after[0];
            const selected = {start:sel.start,end:result.offset};
            for (const style of typingStyles) {
                const styled = format({...row,nodes:after.nodes,runs:runs(after.nodes)},selected,style);
                result.edits.push(...styled.edits);
                after.nodes = styled.nodes;
            }
            result.bias = runs(after.nodes).find(p => p.start < result.offset && p.end >= result.offset)?.index;
        }
        return submit([row],result,sel,lines.length === 1 && sel.start === sel.end && !typingStyles.length);
    }
    function paste(group,sel,blocks) {
        const result=crossing(group) ? distributed(group,sel,blocks,true) : richRange(group,sel,blocks,(i,level)=>{
            const path=[...group[0].path];
            path[path.length-1]+=i;
            return fresh(path,makeHost(level));
        });
        return submit(group,result,{...sel,first:group[0]},false);
    }
    function textRange(group,sel,value) {
        if (group.length===1) return type(group[0],sel,value,true);
        if (value.length>1048576) throw Error("单次粘贴最多 100 万字符。");
        const lines=value.replace(/\r\n?/g,"\n").split("\n",257);
        if (lines.length>256) throw Error("单次粘贴最多 256 行。");
        if (crossing(group)) return submit(group,distributed(group,sel,lines),{...sel,first:group[0]},false);
        const flat=flattened(group,sel);
        const result=splitLines(flat.row,flat.sel,lines,makeHost);
        result.after[0].row=group[0];
        result.edits.unshift(...flat.edits);
        return submit(group,result,{...sel,first:group[0]},false);
    }
    function structure(row,sel,action) {
        const result=outline(row,sel,action,makeScope,path=>fresh(path,makeHost()));
        return result && submit([row],result,sel,false);
    }
    function combine(left,right) {
        if (!left || !right || left.source || right.source) throw Error("这里没有相邻的段落。");
        if (right.hasTags && right.nodes.some(n=>isTag(n) && !undated.has(n)))
            throw Error("后一段含标签创建时间，不能直接合并。");
        requireId(left);
        requireId(right);
        submit([left,right],join(prepare(left),prepare(right)),{start:0},false);
    }
    function replay(back) {
        // Only the in-flight prefix is immutable. Edits made while awaiting
        // IPC must still undo one at a time without saving the entire draft.
        if (back && pending.length <= sent) return false;
        const frame = (back ? pending : redo).pop();
        if (!frame) return false;
        (back ? redo : pending).push(frame);
        apply(frame,!back);
        return true;
    }
    async function flush(send) {
        if (!pending.length || sent) return;
        sent = pending.length;
        const batch = [...pending];
        const changed = new Set(batch.flatMap(frame => frame.after.map(item => item.row)));
        const structural=batch.some(frame=>frame.layout);
        if (structural) {
            // A split list or quote can add a wrapper around existing rows.
            // Verify one descendant so the new container receives its ID.
            const seen=new Set();
            for (const row of rows) for (const parent of ancestry(row)) {
                if (parent.generated && !parent.id && !seen.has(parent)) {
                    seen.add(parent);
                    changed.add(row);
                }
            }
        }
        const targets = rows.filter(row => changed.has(row));
        // An insertion that was in flight when typing started may have
        // acquired its permanent ID. Bind it only when sending this batch.
        const edits = batch.flatMap(frame => frame.edits.map(edit=>edit.kind==="source_block"
            ? {...edit,block:frame.start.row.id??null}:edit));
        const first = batch[0].start;
        const point = {path:first.path,offset:first.offset,bias:first.bias};
        try {
            const parents=structural || batch.some(frame=>frame.scope) ? targets.map(ancestry) : [];
            const lines=targets.map(row=>row.source?sourcePrediction(row):prediction(row));
            parents.forEach((scope,i)=>{lines[i].scope=scope.map(describe);});
            const saved = await send({edits,lines});
            pending.splice(0,sent);
            let index=0;
            for (const frame of batch) if (frame.inserted)
                bindContainer(frame.inserted,saved.inserted?.[index++],bindScope);
            targets.forEach((row,i) => {
                row.id = saved.ids[i];
                parents[i]?.forEach((s,j)=>bindContainer(s,saved.parents?.[i]?.[j],bindScope));
                if (row.id) row.host.dataset.block = row.id;
            });
            return {saved,point};
        } finally {
            sent = 0;
        }
    }
    return {
        rows,type,combine,flush,replay,paste,textRange,structure,
        source:(row,sel,text,language,point)=>submit([row],sourceChange(row,text,language,point),sel,true),
        slash:(row,sel,action,fields)=>submit([row],slash(row,sel,action,fields,makeScope),sel,false),
        object:(row,sel,value,old)=>submit([row],objectChange(row,sel,value,old),sel,false),
        levelRange:(group,sel,level)=>submit(group,levelRange(group,sel,level),{...sel,first:group[0]},false),
        styleRange:(group,sel,style)=>submit(group,styledRange(group,sel,style),{...sel,first:group[0]},false),
        style:(row,sel,style) => submit([row],format(row,sel,style),sel,false),
        get dirty() { return !!pending.length; },
        get redo() { return !!redo.length; },
        get busy() { return !!sent; }
    };
}
