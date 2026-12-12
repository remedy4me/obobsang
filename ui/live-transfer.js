import {extract,readClipboard,serialize} from "./live-clipboard.js";
import {endpoint} from "./live-dom.js";
import {continuous,crossing} from "./live-continuity.js";
import {prepare} from "./live-session.js";

// Treat a multi-paragraph selection as a range on physical rows,
// not a string split on the platform's paragraph separator.
export function readRange(model,hosts) {
    const selection=getSelection();
    const range=selection?.rangeCount===1 && selection.getRangeAt(0);
    const invalid=()=>{throw Error("请选择连续的段落或标题，最多 256 段。");};
    if (!range) invalid();
    function locate(node,offset,end) {
        const el=node.nodeType===Node.ELEMENT_NODE ? node : node.parentElement;
        let row=hosts.get(el?.closest("[data-live-line]"));
        if (!row && node.nodeType===Node.ELEMENT_NODE) {
            row=hosts.get(node.childNodes[offset-Number(end)]);
            if (row) return {row,pos:end ? prepare(row).runs.at(-1).end : 0};
        }
        if (!row) invalid();
        return {row,...endpoint(prepare(row),node,offset)};
    }
    const a=locate(range.startContainer,range.startOffset,false);
    const b=locate(range.endContainer,range.endOffset,true);
    const first=model.rows.indexOf(a.row), last=model.rows.indexOf(b.row);
    if (first<0 || last<first || last-first>=256) invalid();
    const rows=model.rows.slice(first,last+1).map(prepare);
    continuous(rows);
    return {rows,sel:{start:a.pos,end:b.pos,bias:a.bias}};
}

function sameRange(a,b) {
    return a.rows.length===b.rows.length && a.rows.every((row,i)=>row===b.rows[i]) &&
        a.sel.start===b.sel.start && a.sel.end===b.sel.end && a.sel.bias===b.sel.bias;
}

export function transfer({reader,api,notify,get,active,selection}) {
    const modeButton=document.getElementById("livePasteMode");
    const modes={auto:"自动",markdown:"Markdown",plain:"纯文本"};
    let mode="auto",sequence=0;
    function setMode(value) {
        mode=value;
        modeButton.textContent="剪贴板 · "+modes[mode];
        sequence++;
    }
    modeButton.onclick=()=>{
        if (!active() || get().composition) return;
        setMode(mode==="auto" ? "markdown" : mode==="markdown" ? "plain" : "auto");
        notify(mode==="auto" ? "优先粘贴思源或安全富文本。" :
            mode==="markdown" ? "复制时提供 Markdown 源码，粘贴时解析 Markdown。" : "只复制或粘贴纯文本。");
    };
    function copy(event) {
        const {model,current,composition}=get();
        const raw=getSelection();
        // Native inputs can retain the previous document selection in
        // getSelection(). Never hijack copy/cut in a title, search or dialog.
        if (event.defaultPrevented || document.querySelector("dialog[open]") ||
            event.target?.closest?.("input,textarea,select") ||
            (!reader.contains(event.target) && event.target!==document.body)) return;
        if (!model || !event.clipboardData || !raw || raw.isCollapsed ||
            !reader.contains(raw.anchorNode) || !reader.contains(raw.focusNode)) return;
        const cut=event.type==="cut";
        event.preventDefault();
        if (composition || cut && (!current || !active())) return;
        let selected,content;
        try {
            selected=selection();
            content=serialize(extract(selected.rows,selected.sel),selected.rows);
        } catch {
            try { event.clipboardData.setData("text/plain",raw.toString()); }
            catch { notify("未能写入剪贴板。"); return; }
            notify(cut ? "选区包含特殊内容，已复制纯文本，未剪切。" : "选区包含特殊内容，已复制纯文本。");
            return;
        }
        const data=event.clipboardData;
        try {
            data.setData("text/plain",mode==="markdown" ? content["text/markdown"] : content["text/plain"]);
            if (mode!=="plain") {
                for (const type of ["text/html","text/siyuan","text/markdown"]) {
                    try { data.setData(type,content[type]); } catch { /* Optional platform format. */ }
                }
            }
            if (cut) model.textRange(selected.rows,selected.sel,"");
        } catch (error) { notify("未能剪切或复制。"+String(error)); }
    }
    for (const type of ["copy","cut"]) document.addEventListener(type,copy);

    async function paste(data) {
        const {model,current,composition,generation}=get();
        if (!current || !active() || composition) return;
        const request=++sequence;
        const selected=selection(), {rows,sel}=selected;
        const input=readClipboard(data,mode);
        let blocks,reason=input.fallback;
        if (input.format && input.data) {
            try {
                if (input.data.length>524288) throw Error("内容过长");
                blocks=await api("parse_clip",{format:input.format,data:input.data});
            } catch { reason=true; }
            const after=get();
            if (request!==sequence || !active() || after.model!==model || after.current!==current ||
                after.generation!==generation || after.composition || !sameRange(selected,selection())) {
                notify("粘贴位置已变化，未插入内容。");
                return;
            }
        }
        if (blocks) {
            model.paste(rows,sel,blocks);
            return;
        }
        if (!input.plain) return notify("剪贴板没有可安全粘贴的文本。");
        model.textRange(rows,sel,input.plain);
        if (reason) notify("该格式暂不支持，已按纯文本粘贴。");
    }
    return {
        paste:data=>paste(data).catch(e=>notify(e.message||String(e))),
        reset:()=>setMode("auto"),
        cancel:()=>{sequence++;},
    };
}

// In range mode the reader itself is not editable. A native textarea lets
// an IME commit a whole replacement without exposing the document DOM.
export function replaceRange(rows,apply,restoreFocus) {
    const dialog=document.createElement("dialog");
    dialog.id="liveReplacement";
    const title=document.createElement("h3");
    title.id="liveReplaceTitle";
    title.textContent="替换选区 · "+rows.length+" 段";
    dialog.setAttribute("aria-labelledby",title.id);
    const text=document.createElement("textarea");
    text.rows=4;
    text.placeholder="输入替换文字，换行可分段";
    text.setAttribute("aria-label","替换文字");
    const error=document.createElement("div");
    error.setAttribute("role","alert");
    const cancel=document.createElement("button");
    cancel.textContent="取消";
    const save=document.createElement("button");
    save.id="liveReplaceApply";
    save.textContent="替换为纯文本";
    save.disabled=true;
    let composing=false;
    text.oninput=()=>{save.disabled=composing || !text.value;};
    text.addEventListener("compositionstart",()=>{composing=true;save.disabled=true;});
    text.addEventListener("compositionend",()=>{composing=false;text.oninput();});
    dialog.oncancel=e=>{if (composing) e.preventDefault();};
    cancel.onclick=()=>dialog.close();
    save.onclick=()=>{
        if (composing || !text.value || !dialog.open) return;
        try {
            apply(text.value);
            dialog.close();
            restoreFocus();
        } catch (e) { error.textContent=e.message || String(e); }
    };
    dialog.onclose=()=>dialog.remove();
    dialog.append(title);
    if (crossing(rows)) {
        const help=document.createElement("p");
        help.textContent="保留每段及其原结构。输入每行对应一段，缺少的行清空该段选中文字，最多 "+rows.length+" 行。";
        dialog.append(help);
    }
    dialog.append(text,error,cancel,save);
    document.body.append(dialog);
    dialog.showModal();
    text.focus();
}
