// Keep source as a single local text run. It never passes through rich
// paragraph operations. Rust receives only the two writable fields.
const bytes=new TextEncoder();
const plain=/^[a-zA-Z0-9+#_.-]{0,40}$/;
const chart=/^(mermaid|echarts|graphviz|flowchart|mindmap|plantuml|abc|infographic)$/i;

export function sourceError(kind,text,language="") {
    if (/[\x00-\x08\x0b-\x1f\x7f-\x9f]/.test(text)) return "源码含无效控制字符。";
    if (kind==="math") {
        if (!text.trim() || bytes.encode(text).length>32768) return "公式不能为空，最多 32 KiB。";
    } else {
        if (!plain.test(language)||chart.test(language)) return "语言可留空，或填写普通代码语言名称，最多 40 个字符。暂不支持图表。";
        if (bytes.encode(text).length>262144) return "代码最多 256 KiB。";
        if (text.includes("`".repeat(4096)) || text.includes("~".repeat(4096))) return "代码围栏过长。";
    }
    return "";
}
function row(raw,path,host,kind,text,language) {
    return {host,path,type:raw.Type,id:raw.ID,source:kind,protected:true,captured:true,
        nodes:[{Type:"NodeText",Data:text.replace(/\r\n?/g,"\n"),language}]};
}

export function storedSource(raw,path,host) {
    if (!host || !["NodeMathBlock","NodeCodeBlock"].includes(raw.Type) || typeof raw.ID!=="string" || !raw.ID ||
        raw.Data!==undefined && raw.Data!=="" || raw.Properties?.id && raw.Properties.id!==raw.ID ||
        raw.Properties?.fold==="1" || raw.Properties?.["heading-fold"]==="1") return;
    const c=raw.Children;
    if (!Array.isArray(c) || c.some(n=>!n || n.Children!=null && (!Array.isArray(n.Children) || n.Children.length) ||
        n.TableCellRich!==undefined)) return;
    let kind,index,language="";
    if (raw.Type==="NodeMathBlock" && c.length===3 && c[0].Type==="NodeMathBlockOpenMarker" &&
        c[1].Type==="NodeMathBlockContent" && c[2].Type==="NodeMathBlockCloseMarker") {
        kind="math";index=1;
    } else if (raw.Type==="NodeCodeBlock" && c.length===4 && c[0].Type==="NodeCodeBlockFenceOpenMarker" &&
        c[1].Type==="NodeCodeBlockFenceInfoMarker" && c[2].Type==="NodeCodeBlockCode" &&
        c[3].Type==="NodeCodeBlockFenceCloseMarker") {
        kind="code";index=2;
        const info=c[1].CodeBlockInfo??"", fence=c[0].Data??"";
        if (typeof info!=="string" || info.length>56 || raw.CodeBlockInfo!==undefined && raw.CodeBlockInfo!==info ||
            raw.IsFencedCodeBlock===false || (c[3].Data??"")!==fence || typeof fence!=="string" ||
            fence && !/^(`{3,4096}|~{3,4096})$/.test(fence)) return;
        if (raw.CodeBlockFenceChar!==undefined && raw.CodeBlockFenceChar!==(fence||"`").charCodeAt(0) ||
            [raw,c[0],c[3]].some(n=>n.CodeBlockFenceLen!==undefined && n.CodeBlockFenceLen!==(fence.length||3)) ||
            [raw.CodeBlockOpenFence,raw.CodeBlockCloseFence].some(v=>v!==undefined && v!==btoa(fence))) return;
        try { language=atob(info);if (btoa(language)!==info) return; } catch { return; }
    } else return;
    const text=c[index].Data??"";
    if (c[index].Data===null || typeof text!=="string" || sourceError(kind,text,language) && !(kind==="math" && !text) ||
        c.some((n,i)=>i!==index && n.ID || n.Properties?.id && n.Properties.id!==n.ID)) return;
    return {...row(raw,path,host,kind,text,language),contentID:c[index].ID};
}

export function generatedSource(raw,host) {
    const kind=raw.Type==="NodeCodeBlock"?"code":"math";
    return {...row(raw,[],host,kind,raw.Data,atob(raw.CodeBlockInfo||"")),created:true};
}
function values(kind,text,language) {
    return kind==="math"?{kind,text}:{kind,text,language};
}
export function sourcePrediction(row) {
    const n=row.nodes[0];
    const error=sourceError(row.source,n.Data,n.language);
    if (error) throw Error(error);
    return {id:row.id??null,path:row.path,parts:[],source:values(row.source,n.Data,n.language)};
}
export function sourceChange(row,text,language,point) {
    if (!row.source) throw Error("请选择源码块。");
    const n=row.nodes[0];
    if (text===n.Data && language===n.language) return {edits:[]};
    return {nodes:[{...n,Data:text,language}],offset:point.start,bias:point.bias,
        edits:[{kind:"source_block",path:row.path,value:values(row.source,text,language)}]};
}

// Use UTF-16 selection coordinates, including backward selections. A range
// ending at column zero leaves the following line untouched.
export function indent(text,start,end,back=false,unit="    ") {
    const at=start?text.lastIndexOf("\n",start-1)+1:0;
    if (start===end && !back) {
        const spaces=unit==="\t"?unit:unit.slice((start-at)%unit.length);
        const next=start+spaces.length;
        return {text:text.slice(0,start)+spaces+text.slice(end),start:next,end:next};
    }
    let cursor=at, left=start,right=end, output=text.slice(0,at);
    do {
        const stop=text.indexOf("\n",cursor);
        const after=stop===-1?text.length:stop+1;
        const line=text.slice(cursor,after);
        const count=back ? line[0]==="\t"?1:Math.min(unit==="\t"?4:unit.length,/^ */.exec(line)[0].length):0;
        output+=(back?"":unit)+line.slice(count);
        if (back) {
            left-=Math.min(count,Math.max(0,start-cursor));
            right-=Math.min(count,end-cursor);
        } else {
            if (start>cursor) left+=unit.length;
            right+=unit.length;
        }
        cursor=after;
    } while (cursor<end);
    return {text:output+text.slice(cursor),start:left,end:right};
}
export function newline(text,start,end,unit) {
    const prefix=text.slice(start?text.lastIndexOf("\n",start-1)+1:0,start);
    let insert="\n"+/^[ \t]*/.exec(prefix)[0];
    if (unit && /[({\[]\s*$/.test(prefix)) insert+=unit;
    const next=start+insert.length;
    return {text:text.slice(0,start)+insert+text.slice(end),start:next,end:next};
}
