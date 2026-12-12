// Keep a lightweight hierarchy beside the flat row sequence. Slots count
// real structural markers, even though markers have no editable text.
import {replace,split} from "./live-model.js";

const slots=new WeakMap();
const scopeTypes=new Set(["NodeDocument","NodeList","NodeListItem","NodeBlockquote","NodeCallout","NodeSuperBlock"]);
const kind=s=>s?.raw?.Type;
const type=s=>s.raw.ListData?.Typ ?? 0;
const list=s=>kind(s)==="NodeList";
const item=s=>kind(s)==="NodeListItem";
const host=s=>s.row?.host ?? s.host;
const invalid=()=>{throw Error("请在普通列表或引述中操作。混合列表、复杂标记或折叠块暂不支持。");};
const tail=()=>{throw Error("仅支持从末尾退出，请先将光标放到最后一项。");};
function slot(row) {
    if (!slots.has(row)) slots.set(row,{row});
    return slots.get(row);
}
export function indexContainers(doc,hosts,byNode) {
    function build(raw,parent,depth) {
        const row=byNode.get(raw);
        if (row) {
            const part=slot(row);
            part.parent=parent;
            return part;
        }
        const part={raw,parent,host:hosts.get(raw),id:raw.ID};
        if (scopeTypes.has(raw.Type) && depth<64 && Array.isArray(raw.Children))
            part.children=raw.Children.map(child=>build(child,part,depth+1));
        return part;
    }
    build(doc,null,0);
}

export function spliceRows(from,to) {
    const parent=slot(from[0].row).parent;
    if (!parent) return;
    const next=to.map(({row})=>{
        const part=slot(row);
        part.parent=parent;
        return part;
    });
    parent.children.splice(from[0].row.path.at(-1),from.length,...next);
}
export function trail(row) {
    const result=[];
    for (let s=slot(row).parent;s;s=s.parent) result.unshift(s);
    return result;
}
export const ancestry=row=>trail(row).slice(1);
export const describe=s=>[kind(s),s.id ?? null,list(s)||item(s) ? type(s) : null];
export function bindContainer(s,id,bind) {
    if (!s.id && id) {
        s.id=id;
        if (s.generated) {
            s.raw.ID=id;
            bind?.(host(s),s.raw);
        }
    }
}

function known(s) {
    if (!s.children || (!s.id && !s.generated) || s.raw.Properties?.fold==="1") invalid();
}
function validList(s) {
    known(s);
    if (!list(s) || ![0,1,3].includes(type(s)) || !s.raw.ListData || !s.children.length) invalid();
    for (const li of s.children) {
        if (!item(li) || !li.children?.length || !li.raw.ListData || type(li)!==type(s) ||
            (kind(li.children[0])==="NodeTaskListItemMarker")!==(type(li)===3) ||
            type(li)===1 && (li.raw.ListData.Delimiter ?? 46)!==46) invalid();
    }
}
function disposable(s) {
    const extra=(obj,allowed)=>Object.keys(obj ?? {}).some(k=>!allowed.includes(k));
    const n=s.raw;
    if (extra(n,["Type","ID","Children","Properties","ListData","Data"]) ||
        extra(n.Properties,["id","updated"]) ||
        extra(n.ListData,["Typ","Tight","BulletChar","Padding","Checked","Marker","Num","Start","Delimiter"]) ||
        !/^(?:[-*+]|\d+\.)?$/.test(n.Data ?? "")) throw Error("外层块含独立属性，不能安全移除。");
    const marker=s.children[0]?.raw;
    if (kind(s)==="NodeBlockquote" || item(s) && type(s)===3) {
        if (extra(marker,["Type","Data","TaskListItemChecked","TaskListItemMarker"]) ||
            !["",">","[ ]","[x]","[X]"].includes(marker?.Data ?? "") ||
            ![0,32,88,120].includes(marker?.TaskListItemMarker ?? 0)) invalid();
    }
}
function freeAfter(scope,index) {
    if (["NodeKramdownBlockIAL","NodeKramdownSpanIAL"].includes(kind(scope.children[index+1]))) invalid();
}

// Plan changes before mutating the model. Store the affected child arrays
// in one undo frame; moved paragraphs and their protected DOM stay alive.
function plan(line,change,newLine,make) {
    const before=new Map(),after=new Map();
    function edit(parent) {
        if (!after.has(parent)) {
            before.set(parent,parent.children);
            after.set(parent,[...parent.children]);
        }
        return after.get(parent);
    }
    function create(raw,children,id) {
        if (id) raw.ID=id;
        const made={raw,id,children:[],host:make?.(raw),generated:true};
        edit(made).push(...children);
        return made;
    }
    const marker=Type=>({raw:{Type}});
    const makeItem=(t,children,checked=false,id)=>create({Type:"NodeListItem",ListData:{Typ:t,...(t===3?{Checked:checked}:{})}},
        t===3 ? [marker("NodeTaskListItemMarker"),...children] : children,id);
    const makeList=(t,children,id)=>create({Type:"NodeList",ListData:{Typ:t}},children,id);
    function nest(owner,t,items) {
        known(owner);
        const last=owner.children.at(-1);
        if (list(last)) {
            validList(last);
            if (type(last)!==t) invalid();
            edit(last).push(...items);
        } else {
            if (!last?.row && (!last?.id || kind(last)?.endsWith("Marker"))) invalid();
            edit(owner).push(makeList(t,items));
        }
    }
    const parent=line.parent;
    const p=parent.children.indexOf(line);
    const owner=parent.parent;
    if (change.action==="insertBefore") {
        if (p<0 || list(parent)) invalid();
        edit(parent).splice(p,0,newLine);
    } else if (change.action==="wrap") {
        if (item(parent)) invalid();
        const t=change.style==="number"?1:change.style==="bullet"?0:3;
        edit(parent)[p]=change.style==="quote"
            ? create({Type:"NodeBlockquote"},[marker("NodeBlockquoteMarker"),line])
            : makeList(t,[makeItem(t,[line],change.style==="done")]);
    } else if (change.action==="exit_quote") {
        known(parent);
        if (kind(parent)!=="NodeBlockquote" || kind(parent.children[0])!=="NodeBlockquoteMarker") invalid();
        const i=owner.children.indexOf(parent);
        freeAfter(owner,i);
        const children=edit(parent);
        children.splice(p,1);
        if (children.length===1) {
            disposable(parent);
            edit(owner)[i]=line;
        } else {
            const rest=p>1 && p<children.length ?
                [create({Type:"NodeBlockquote"},[marker("NodeBlockquoteMarker"),...children.splice(p)])] : [];
            edit(owner).splice(i+Number(p>1),0,line,...rest);
        }
    } else {
        known(parent);
        if (!item(parent)) invalid();
        validList(owner);
        const i=owner.children.indexOf(parent), t=type(owner);
        const above=owner.parent,j=above.children.indexOf(owner);
        freeAfter(above,j);
        if (change.action==="indent") {
            if (!i) throw Error("首项没有可缩进到的上一项。");
            edit(owner).splice(i,1);
            nest(owner.children[i-1],t,[parent]);
        } else if (change.action==="next") {
            const rest=edit(parent).splice(p+1);
            edit(owner).splice(i+1,0,makeItem(t,[newLine,...rest]));
        } else if (change.action==="taskify") {
            if (t!==0 || i!==0 || owner.children.length!==1 || p!==0) invalid();
            const task=makeItem(3,edit(parent).splice(0),change.checked,parent.id);
            const tasks=makeList(3,[task],owner.id);
            for (const [current,previous] of [[task,parent],[tasks,owner]]) {
                current.raw={...previous.raw,...current.raw,ListData:{...previous.raw.ListData,...current.raw.ListData}};
            }
            edit(above)[j]=tasks;
        } else if (item(above)) {
            if (j+1!==above.children.length) tail();
            validList(above.parent);
            if (type(above.parent)!==t) invalid();
            const rest=edit(owner).splice(i+1);
            edit(owner).pop();
            if (!i && rest.length && !list(parent.children.at(-1))) {
                edit(owner).push(...rest);
                edit(above).pop();
                edit(parent).push(owner);
            } else {
                if (rest.length) nest(parent,t,rest);
                if (i===0) {
                    disposable(owner);
                    edit(above).pop();
                }
            }
            edit(above.parent).splice(above.parent.children.indexOf(above)+1,0,parent);
        } else {
            if (p!==Number(t===3) || p+1!==parent.children.length) invalid();
            disposable(parent);
            edit(parent).pop();
            const children=edit(owner);
            children.splice(i,1);
            if (!children.length) {
                disposable(owner);
                edit(above)[j]=line;
            } else {
                const rest=i>0 && i<children.length ? [makeList(t,children.splice(i))] : [];
                edit(above).splice(j+Number(i>0),0,line,...rest);
            }
        }
    }

    let root=parent;
    while (root.parent) root=root.parent;
    function walk(s,path,apply) {
        if (path.length>63 && s.row) throw Error("层级过深，请减少缩进。");
        if (s.row) {
            if (apply) s.row.path=path;
        } else (apply ? s.children : after.get(s) ?? s.children)?.forEach((child,i)=>walk(child,[...path,i],apply));
    }
    walk(root,[],false);
    return forward=>{
        const [from,to]=forward?[before,after]:[after,before];
        // Detach moved containers before adopting one of their former
        // ancestors (e.g. first-child outdent carries the remaining list).
        for (const [scope,children] of from) {
            const retained=new Set(to.get(scope));
            for (const child of children) if (!retained.has(child)) host(child)?.remove?.();
        }
        for (const [scope,children] of to) {
            scope.children=children;
            for (const child of children) child.parent=scope;
            if (!scope.host?.insertBefore) continue;
            let anchor=null;
            for (let i=children.length-1;i>=0;i--) {
                const el=host(children[i]);
                if (!el) continue;
                if (el.parentNode!==scope.host || el.nextSibling!==anchor) scope.host.insertBefore(el,anchor);
                anchor=el;
            }
        }
        walk(root,[],true);
    };
}

const shortcuts=new Map([["-","bullet"],["*","bullet"],["+","bullet"],["1.","number"],["[ ]","task"],["[x]","done"],["[X]","done"],[">","quote"]]);
// Non-editable siblings still occupy native paths. Include them in the
// same layout undo plan as list wrappers, without adding a fake text row.
export function beforeRow(row,raw,make,source) {
    const part=slot(row);
    if (!part.parent) invalid();
    const inserted=source ? Object.assign(slot(source),{raw,generated:true}) : {raw,host:make?.(raw),generated:true};
    const layout=plan(part,{action:"insertBefore"},inserted,make);
    return {layout,inserted};
}
export function context(row) {
    const parent=slot(row).parent;
    return item(parent)?"item":kind(parent)==="NodeBlockquote"?"quote":"plain";
}

export function outline(row,sel,action,make,newRow) {
    const part=slot(row), where=context(row);
    let change={action},nodes=row.nodes,edits=[],offset=sel.start,bias=sel.bias,after,next;
    if (["bullet","number","task","quote"].includes(action)) {
        change={action:"wrap",style:action};
    } else if (action==="shortcut") {
        if (row.type!=="NodeParagraph" || row.nodes.length!==1 || row.nodes[0].Type!=="NodeText" ||
            sel.start!==sel.end || sel.start!==row.nodes[0].Data?.length) return;
        const style=shortcuts.get(row.nodes[0].Data);
        if (!style) return;
        if (where==="item") {
            if (!["done","task"].includes(style) || type(part.parent)!==0 ||
                part.parent.raw.ListData?.Checked!==undefined ||
                part.parent.parent.children.length!==1 || part.parent.children[0]!==part) return;
            change={action:"taskify",checked:style==="done"};
        } else change={action:"wrap",style};
        ({nodes,edits,offset,bias}=replace(row,{start:0,end:sel.end},""));
    } else if (action==="enter") {
        if (where==="plain" || row.type!=="NodeParagraph") return;
        const blank=row.nodes.every(n=>n.Type==="NodeText" && !n.Data);
        if (blank && (where==="quote" || part.parent.children.length===1+Number(type(part.parent)===3))) {
            change={action:where==="quote"?"exit_quote":"outdent"};
        } else if (where==="item") {
            const splitResult=split(row,sel);
            const path=[...row.path];
            path[path.length-1]++;
            next=newRow(path);
            after=[{row,nodes:splitResult.nodes},{row:next,nodes:splitResult.right}];
            edits=splitResult.edits;
            offset=0;bias=undefined;
            change={action:"next"};
        } else return;
    } else if (action==="outdent" && where==="quote") change={action:"exit_quote"};
    if (row.type!=="NodeParagraph" || !row.id && !row.created || !part.parent) invalid();
    if (next && row.hasTags) throw Error("标签所在列表项暂不支持拆分。");
    const layout=plan(part,change,next && slot(next),make);
    edits.push({kind:"outline",path:next?.path ?? row.path,change});
    return {layout,edits,nodes,after,offset,bias};
}
