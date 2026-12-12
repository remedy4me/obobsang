// Copy values from the immutable model, never the rendered WebView tree.
// All HTML below is an outbound clipboard string. Inbound markup is parsed
// by the bounded, offline Rust tokenizer before it can become a draft.
import {crossing,markdownLines} from "./live-continuity.js";
const fail = () => { throw Error("所选范围含暂不支持的富文本片段。"); };
const escape = s => s.replaceAll("&","&amp;").replaceAll("<","&lt;").replaceAll(">","&gt;")
    .replaceAll('"',"&quot;").replaceAll("'","&#39;");
const inline = new Set(["strong","em","s","u","mark","code"]);
const id = /^\d{14}-[a-z0-9]{7}$/;

function selected(part,a,b) {
    if (part.ial || part.node?.Properties) fail();
    if (!part.atomic) return {text:part.value.slice(a,b),style:part.styles.join(" ")};
    const n = part.node, style = n.TextMarkType;
    if (["NodeBr","NodeHardBreak","NodeSoftBreak"].includes(n.Type)) return {text:"\n",style:""};
    if (n.Type !== "NodeTextMark") fail();
    if (style === "block-ref" && id.test(n.TextMarkBlockRefID) &&
        ["s","d"].includes(n.TextMarkBlockRefSubtype)) {
        return {text:n.TextMarkTextContent || n.TextMarkBlockRefID,style,
            target:n.TextMarkBlockRefID,subtype:n.TextMarkBlockRefSubtype};
    }
    if (style === "inline-math" && n.TextMarkInlineMathContent) return {text:n.TextMarkInlineMathContent,style};
    if (style === "a" && n.TextMarkTextContent &&
        /^(?:https?:\/\/|mailto:|siyuan:\/\/blocks\/\d{14}-[a-z0-9]{7}$)/.test(n.TextMarkAHref) &&
        !/[\s\u0000-\u001f<>"\\]/.test(n.TextMarkAHref)) {
        return {text:n.TextMarkTextContent,style,href:n.TextMarkAHref,title:n.TextMarkATitle || ""};
    }
    fail();
}

export function extract(rows,sel) {
    let count = 0;
    const blocks = rows.map((row,i) => {
        const start = i ? 0 : sel.start, limit = row.runs.at(-1).end;
        const end = i === rows.length-1 ? sel.end : limit;
        const parts = [];
        for (const p of row.runs) {
            const left = Math.max(start,p.start), right = Math.min(end,p.end);
            if (left >= right) continue;
            parts.push(selected(p,left-p.start,right-p.start));
            if (++count > 4096) fail();
        }
        return {level:start === 0 && end === limit ? row.level || 0 : 0,parts};
    });
    if (blocks.length > 256 || new TextEncoder().encode(JSON.stringify(blocks)).length > 524288) fail();
    return blocks;
}

function encode(text) {
    const bytes = new TextEncoder().encode(text);
    let raw = "";
    for (let i=0;i<bytes.length;i+=8192) raw += String.fromCharCode(...bytes.subarray(i,i+8192));
    return btoa(raw);
}

function freshId() {
    const date = new Date().toISOString().slice(0,19).replace(/\D/g,"");
    const suffix = crypto.getRandomValues(new Uint32Array(1))[0].toString(16).padStart(8,"0").slice(-7);
    return date+"-"+suffix;
}

function domPart(p) {
    const text = escape(p.text);
    if (!p.style) return text;
    if (p.style === "block-ref") return '<span data-type="block-ref" data-subtype="'+escape(p.subtype)+'" data-id="'+escape(p.target)+'">'+text+'</span>';
    if (p.style === "inline-math") return '<span data-type="inline-math" data-subtype="math" data-content="'+text+'" contenteditable="false" class="render-node"></span>';
    if (p.style === "a") return '<span data-type="a" data-href="'+escape(p.href)+'"'+
        (p.title ? ' data-title="'+escape(p.title)+'"' : "")+'>'+text+'</span>';
    const styles = p.style.split(" ");
    if (!styles.every(k => inline.has(k))) fail();
    const code = styles.includes("code");
    return (code ? "\u200b" : "") + '<span data-type="'+p.style+'">'+(code ? "\u2060" : "")+text+"</span>"+(code ? "\u200b" : "");
}

function htmlPart(p) {
    const text = escape(p.text).replaceAll("\n","<br>");
    if (p.style === "a" || p.style === "block-ref") {
        const href = p.style === "a" ? p.href : "siyuan://blocks/"+p.target;
        return '<a href="'+escape(href)+'">'+text+"</a>";
    }
    if (p.style === "inline-math") return "$"+text+"$";
    if (!p.style) return text;
    return p.style.split(" ").reverse().reduce((value,tag) => {
        if (!inline.has(tag)) fail();
        return "<"+tag+">"+value+"</"+tag+">";
    },text);
}

function markdown(p) {
    if (p.style === "block-ref") {
        const q = p.subtype === "s" ? '"' : "'";
        return "(("+p.target+" "+q+p.text.replaceAll("\\","\\\\").replaceAll(q,"\\"+q)+q+"))";
    }
    if (p.style === "inline-math") return "$"+p.text+"$";
    const literal = p.text.replace(/[\\*_[\]~#<>$|!]/g,"\\$&").replaceAll(String.fromCharCode(96),"\\"+String.fromCharCode(96));
    if (p.style === "a") return "["+literal+"]("+p.href.replace(/[()]/g,encodeURIComponentSafe)+")";
    if (!p.style) return literal;
    const styles = p.style.split(" ");
    let result = literal;
    if (styles.includes("code")) {
        let length=1;
        for (const [match] of p.text.matchAll(/\x60+/g)) length=Math.max(length,match.length+1);
        const fence=String.fromCharCode(96).repeat(length);
        const pad=/^\x60|\x60$/.test(p.text) ? " " : "";
        result = fence+pad+p.text+pad+fence;
    }
    for (const style of styles) {
        if (style === "code") continue;
        if (style === "u") result = "<u>"+result+"</u>";
        else {
            const wrapper = {strong:"**",em:"*",s:"~~",mark:"=="}[style];
            result = wrapper+result+wrapper;
        }
    }
    return result;
}
function encodeURIComponentSafe(c) { return c === "(" ? "%28" : "%29"; }

export function serialize(blocks,rows) {
    const native = [], rich = [], plain = [], md = [];
    for (const {level,parts} of blocks) {
        if (!Number.isInteger(level) || level<0 || level>6) fail();
        const name = level ? "h"+level : "p";
        const attrs = level ? 'data-subtype="'+name+'" ' : "";
        native.push('<div '+attrs+'data-node-id="'+freshId()+'" data-node-index="'+(native.length+1)+
            '" data-type="'+(level ? "NodeHeading" : "NodeParagraph")+'" class="'+name+
            '"><div contenteditable="true" spellcheck="false">'+parts.map(domPart).join("")+
            '</div><div class="protyle-attr" contenteditable="false">\u200b</div></div>');
        rich.push("<"+name+">"+parts.map(htmlPart).join("")+"</"+name+">");
        plain.push(parts.map(p=>p.text).join(""));
        md.push((level ? "#".repeat(level)+" " : "")+parts.map(markdown).join(""));
    }
    const source = native.join("");
    if (new TextEncoder().encode(source).length>524288) fail();
    return {"text/plain":plain.join("\n"),"text/markdown":rows && crossing(rows) ? markdownLines(rows,md) : md.join("\n\n"),"text/siyuan":source,
        "text/html":"<!--data-siyuan='"+encode(source)+"'-->"+rich.join("")};
}

export function readClipboard(data,mode) {
    const get = type => data?.getData(type) || "";
    const plain = get("text/plain");
    if (mode === "plain") return {plain};
    if (mode === "markdown") return {plain,format:"markdown",data:get("text/markdown") || plain};
    const direct = get("text/siyuan");
    if (direct) return {plain,format:"siyuan",data:direct};
    const html = get("text/html");
    if (html) {
        if (html.length>2*1024*1024) return {plain,fallback:true};
        const match = html.match(/<!--data-siyuan='([A-Za-z0-9+/=]+)'-->/);
        if (match) {
            try {
                const bytes = Uint8Array.from(atob(match[1]),c=>c.charCodeAt(0));
                return {plain,format:"siyuan",data:new TextDecoder("utf-8",{fatal:true}).decode(bytes)};
            } catch { return {plain,fallback:true}; }
        }
        // Fast path only for rejection. The Rust parser remains authoritative.
        if (/<\s*(?:img|script|iframe|object|video|svg|link|style|audio)\b/i.test(html)) return {plain,fallback:true};
        return {plain,format:"html",data:html};
    }
    const md = get("text/markdown");
    return md ? {plain,format:"markdown",data:md} : {plain};
}
