// Only simple, whole marks are editable. Unknown native fields, mixed
// styles and paired span attributes remain protected.
import {point,runs} from "./live-model.js";
import {inline,richRange} from "./live-range.js";

const validId=/^\d{14}-[a-z0-9]{7}$/;
const size=s=>new TextEncoder().encode(s).length;
const control=/[\u0000-\u001f\u007f-\u009f]/;
const styles={formula:"inline-math",reference:"block-ref",tag:"tag",link:"a"};
const fail=()=>{throw Error("请选择普通文字或完整的简单引用、标签、链接或公式。");};

export function validTag(text) {
    return typeof text==="string" && size(text)<=1024 && !control.test(text) &&
        !/[#,]/.test(text) && !text.endsWith("\u200d") &&
        text.split("/").every(p=>p && p.trim()===p);
}
function validLink(href) {
    if (!href || size(href)>8192 || control.test(href) || /[\s\\<>"]/.test(href)) return false;
    if (href.startsWith("siyuan://blocks/")) return validId.test(href.slice("siyuan://blocks/".length));
    try {
        const url=new URL(href);
        if (href.startsWith("mailto:")) return !!url.pathname;
        return /^https?:\/\//.test(href) && !!url.host && !url.username && !url.password;
    } catch { return false; }
}
export function objectValue(part) {
    const n=part?.node;
    if (part?.atomic && !part.ial && n?.Type==="NodeTextMark" && n.TextMarkType==="inline-math"
        && Object.keys(n).length===3 && typeof n.TextMarkInlineMathContent==="string" && !/[\r\n]/.test(n.TextMarkInlineMathContent))
        return {kind:"formula",text:n.TextMarkInlineMathContent};
    if (!part?.atomic || part.ial || n?.Type!=="NodeTextMark" || typeof n.TextMarkTextContent!=="string") return;
    const text=n.TextMarkTextContent;
    if (control.test(text)) return;
    const simple=(...extra)=>Object.keys(n).every(k=>["Type","TextMarkType","TextMarkTextContent",...extra].includes(k));
    if (n.TextMarkType==="block-ref" && validId.test(n.TextMarkBlockRefID) &&
        ["d","s"].includes(n.TextMarkBlockRefSubtype) && simple("TextMarkBlockRefID","TextMarkBlockRefSubtype"))
        return {kind:"reference",target:n.TextMarkBlockRefID,subtype:n.TextMarkBlockRefSubtype,text};
    if (n.TextMarkType==="tag" && simple()) return {kind:"tag",text:text.replace(/\u200d+$/,"")};
    if (n.TextMarkType==="a" && simple("TextMarkAHref","TextMarkATitle") &&
        typeof n.TextMarkAHref==="string" && validLink(n.TextMarkAHref) &&
        (!("TextMarkATitle" in n) || typeof n.TextMarkATitle==="string" && !control.test(n.TextMarkATitle)))
        return {kind:"link",href:n.TextMarkAHref,title:n.TextMarkATitle||"",text};
}
export function selectedText(row,sel) {
    const parts=row.runs.filter(p=>p.end>sel.start && p.start<sel.end && !p.gap);
    if (sel.start!==sel.end && parts.some(p=>p.atomic || p.ial || p.styles.length || p.node.Properties)) fail();
    return parts.map(p=>p.value.slice(Math.max(0,sel.start-p.start),sel.end-p.start)).join("");
}

function check(value) {
    const {kind,text}=value;
    if (kind==="remove") return;
    if (kind==="formula") {
        if (!text?.trim() || /[\x00-\x08\x0a-\x1f\x7f-\x9f]/.test(text) || size(text)>32768)
            throw Error("行内公式需为单行 LaTeX，最多 32 KiB。");
        return;
    }
    if (kind==="text") {
        if (typeof text!=="string" || text.includes("\0") || size(text)>65536) fail();
        return;
    }
    if (!text?.trim() || control.test(text) || size(text)>4096) throw Error("请填写不超过 4096 字节的单行文字。");
    if (kind==="reference" && (!validId.test(value.target) || !["d","s"].includes(value.subtype)))
        throw Error("请选择引用目标。");
    if (kind==="tag" && !validTag(text)) throw Error("请检查标签名和层级，不能有空段、井号或逗号。");
    if (kind==="link" && (!validLink(value.href) || size(value.title)>4096 || control.test(value.title)))
        throw Error("请检查链接和标题。支持 http、https、mailto 和思源块链接。");
}
// Lute can coalesce two adjacent marks and drop the first subtype.
// Match the native space separator used by the Rust projection.
function separate(nodes,at) {
    const style=nodes[at]?.TextMarkType;
    if (["a","block-ref","tag","inline-math"].includes(style) && nodes[at-1]?.TextMarkType===style) {
        nodes.splice(at,0,{Type:"NodeText",Data:" "});
        return 1;
    }
    return 0;
}
export function objectChange(row,sel,value,old) {
    check(value);
    const style=styles[value.kind];
    const part={...value,style:style??""};
    if (!old) {
        if (!style) fail();
        // Match the clipboard split exactly, including its UTF-16 caret
        // and attribute boundaries. Submit just a typed object payload.
        selectedText(row,sel);
        const result=richRange([row],sel,[{level:0,parts:[part]}]);
        const nodes=result.after[0].nodes;
        const at=runs(nodes).find(p=>p.atomic && p.end===result.offset)?.index;
        if (at===undefined) fail();
        separate(nodes,at+1);
        result.offset+=separate(nodes,at);
        const {index,offset}=result.edits.pop().insertion;
        result.edits.push({kind:"inline_object",patch:{parent:row.path,index,offset,value}});
        return result;
    }
    const before=objectValue(old);
    if (!before || row.nodes[old.index]!==old.node || (!style && !["remove","text"].includes(value.kind))
        || style && before.kind!==value.kind) fail();
    const nodes=[...row.nodes];
    nodes.splice(old.index,1,...(value.kind==="remove" ? [] : [inline(part)]));
    if (style) separate(nodes,old.index+1);
    const offset=old.start+separate(nodes,old.index)+(value.kind==="remove"?0:value.kind==="text"?value.text.length:1);
    return {nodes,offset,edits:[{kind:"inline_object",patch:{
        parent:row.path,index:old.index,old:styles[before.kind],value
    }}]};
}

// Inspect only committed input in the current plain text run. A cancelled
// picker leaves the typed delimiters where the user put them.
export function trigger(row,sel,input) {
    if (!input || sel.start!==sel.end || !/[（(\[【#]$/.test(input)) return;
    const p=point(row.runs,sel.end,sel.bias);
    if (!p || p.gap || p.styles.length || p.ial || p.node.Properties) return;
    const end=sel.end;
    const prefix=p.value.slice(Math.max(0,end-p.start-1026),end-p.start);
    const pair=prefix.slice(-2);
    if (["((","（（","[[","【【"].includes(pair) && prefix.at(-3)!=="\\")
        return {kind:"reference",sel:{start:end-2,end,bias:p.index}};
    if (!prefix.endsWith("#")) return;
    const at=prefix.lastIndexOf("#",prefix.length-2);
    if (at<0 || at===prefix.length-1 || at>0 && /[\\#]/.test(prefix[at-1])) return;
    const text=prefix.slice(at+1,-1);
    if (validTag(text)) return {kind:"tag",text,sel:{start:end-prefix.length+at,end,bias:p.index}};
}
