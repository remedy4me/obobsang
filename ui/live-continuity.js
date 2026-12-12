// A path indexes native slots including task flags and punctuation. A gap
// between two editable rows might contain a table or a hidden subtree.
// Only cross a boundary when the paths prove there is no such gap.
import {trail} from "./live-outline.js";

const blocked=()=>{throw Error("选区跨过隐藏块、特殊内容或不完整的结构，请缩小选区。");};
const at=(scope,i)=>scope.children.at(i)?.raw?.Type;
function bounds(scope) {
    const n=scope.children.length, raw=scope.raw;
    function marker(index) {
        const m=scope.children.at(index)?.raw;
        if (!m || m.ID || m.Children?.length || m.Properties?.id) blocked();
        return m;
    }
    if (scope.parent && !scope.id && !scope.generated || raw.Properties?.fold==="1") blocked();
    switch (raw.Type) {
    case "NodeDocument": return [0,n-1];
    case "NodeList":
        if (![0,1,3].includes(raw.ListData?.Typ ?? 0)) blocked();
        return [0,n-1];
    case "NodeListItem": {
        const t=raw.ListData?.Typ ?? 0;
        if (scope.parent.raw.Type!=="NodeList" || (scope.parent.raw.ListData?.Typ ?? 0)!==t ||
            (t===3)!==(at(scope,0)==="NodeTaskListItemMarker")) blocked();
        if (t===3) {
            const m=marker(0);
            if (![0,32,88,120].includes(m.TaskListItemMarker ?? 0) || !["","[ ]","[x]","[X]"].includes(m.Data ?? "")) blocked();
        }
        return [Number(t===3),n-1];
    }
    case "NodeBlockquote":
        if (at(scope,0)!=="NodeBlockquoteMarker") return [0,n-1];
        if (!["",">"].includes(marker(0).Data ?? "")) blocked();
        return [1,n-1];
    case "NodeSuperBlock":
        if (at(scope,0)!=="NodeSuperBlockOpenMarker" || at(scope,1)!=="NodeSuperBlockLayoutMarker" ||
            !["col","row"].includes(marker(1).Data) || at(scope,-1)!=="NodeSuperBlockCloseMarker") blocked();
        marker(0);
        marker(-1);
        return [2,n-2];
    default: blocked();
    }
}

export function crossing(rows) {
    if (!rows.length) return false;
    const parent=rows[0].path.slice(0,-1);
    return rows.some(({path})=>path.length!==parent.length+1 || parent.some((v,i)=>path[i]!==v));
}

export function continuous(rows) {
    if (!rows.length || rows.length>256) throw Error("一次最多选择 256 段。");
    if (rows.some(row=>row.source)) throw Error("跨段选区不能覆盖代码块或公式块。");
    if (!crossing(rows)) {
        if (rows.some((r,i)=>r.path.at(-1)!==rows[0].path.at(-1)+i)) blocked();
        return false;
    }
    const identities=new Map();
    function remember(part) {
        if (!part.id) return;
        if (identities.has(part.id) && identities.get(part.id)!==part) blocked();
        identities.set(part.id,part);
    }
    let previous;
    for (const row of rows) {
        if ((!row.id && !row.created) || row.hiddenHeading) blocked();
        remember(row);
        const route=trail(row);
        if (route.length!==row.path.length || !route.length) blocked();
        const slots=route.map((scope,i)=>{
            remember(scope);
            const index=row.path[i], child=scope.children[index];
            const [first,last]=bounds(scope);
            if (index<first || index>last || (route[i+1] ? child!==route[i+1] : child?.row!==row)) blocked();
            return {scope,index,first,last};
        });
        if (previous) {
            const d=slots.findIndex((s,i)=>s.index!==previous[i]?.index);
            if (d<0 || slots[d].scope!==previous[d]?.scope || slots[d].index!==previous[d].index+1 ||
                previous.slice(d+1).some(s=>s.index!==s.last) ||
                slots.slice(d+1).some(s=>s.index!==s.first)) blocked();
        }
        previous=slots;
    }
    return true;
}

// Markdown can express list/quote ancestry without carrying over block
// identities. A partial list starts at its first selected item.
export function markdownLines(rows,lines) {
    const seen=new Set();
    let remaining=1048576;
    return rows.map((row,i)=>{
        let prefix="",continuation="";
        for (const [depth,s] of trail(row).entries()) {
            if (s.raw.Type==="NodeBlockquote") {
                prefix+="> ";
                continuation+="> ";
            }
            if (s.raw.Type!=="NodeListItem") continue;
            const t=s.raw.ListData?.Typ;
            const number=(s.parent.children[0].raw.ListData?.Num ?? 1)+row.path[depth-1];
            const ordinal=Number.isSafeInteger(number) && number>0 && number<1e9 ? number : 1;
            const marker=t===1 ? ordinal+". " : "- ";
            const spaces=" ".repeat(marker.length);
            const flag=s.children[0]?.raw;
            const checked=flag?.TaskListItemMarker ? flag.TaskListItemMarker!==32 :
                flag?.TaskListItemChecked || /^\[x\]$/i.test(flag?.Data ?? "") || s.generated && s.raw.ListData?.Checked;
            const box=t===3 ? (checked ? "[x] " : "[ ] ") : "";
            prefix+=seen.has(s) ? spaces : marker+box;
            continuation+=spaces;
            seen.add(s);
        }
        remaining-=prefix.length+lines[i].length+(lines[i].match(/\n/g)?.length ?? 0)*continuation.length;
        if (remaining<0) throw Error("选区过长，请分段复制。");
        return prefix+lines[i].replaceAll("\n","\n"+continuation);
    }).join("\n\n");
}
