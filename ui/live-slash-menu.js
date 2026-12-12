import {matches} from "./live-slash.js";

function append(parent,tag,id,label) {
    const node=document.createElement(tag);
    if (id) node.id=id;
    if (label) node.textContent=label;
    parent.append(node);
    return node;
}

// Search text belongs to this dialog until the user chooses a command or
// requests literal input. No speculative document edits during composition.
export function openSlashMenu({row,prefix,apply,resume}) {
    if (document.querySelector("dialog[open]")) return;
    const dialog=append(document.body,"dialog","liveSlashDialog");
    dialog.setAttribute("aria-labelledby","liveSlashTitle");
    const title=append(dialog,"h3","liveSlashTitle","块命令");
    const menu=append(dialog,"div","liveSlashMenu");
    const input=append(menu,"input","liveSlashFilter");
    input.placeholder="搜索标题、待办、代码块…";
    input.autocomplete="off";
    input.spellcheck=false;
    input.setAttribute("aria-label","筛选块命令");
    input.setAttribute("role","combobox");
    input.setAttribute("aria-controls","liveSlashList");
    input.setAttribute("aria-expanded","true");
    const list=append(menu,"div","liveSlashList");
    list.setAttribute("role","listbox");
    const hint=append(menu,"small","liveSlashHint");
    const form=append(dialog,"div","liveSlashDetail");
    form.hidden=true;
    const language=append(form,"input","liveSlashLanguage");
    language.placeholder="代码语言（可选，如 rust）";
    language.spellcheck=false;
    language.setAttribute("aria-label","代码语言");
    const source=append(form,"textarea","liveSlashSource");
    source.spellcheck=false;
    source.rows=8;
    append(form,"small",null,"插在当前段落前，保留原文。Ctrl / ⌘ + Enter 插入。");
    const error=append(dialog,"div","liveSlashError");
    error.setAttribute("role","alert");
    const warning=append(dialog,"label","liveSlashWarning");
    warning.hidden=true;
    const discard=append(warning,"input","liveSlashDiscard");
    discard.type="checkbox";
    append(warning,"span",null,"放弃未插入的代码或公式草稿");
    const footer=append(dialog,"footer");
    const literal=append(footer,"button","liveSlashLiteral","按原文输入");
    literal.hidden=!prefix;
    const back=append(footer,"button","liveSlashBack","返回");
    const cancel=append(footer,"button","liveSlashCancel","取消");
    const submit=append(footer,"button","liveSlashApply","插入");

    let items=[],index=0,detail,composing=false;
    const drafts={};
    function safeToLeave(action) {
        if (detail) drafts[detail]=source.value;
        if (discard.checked || !Object.entries(drafts).some(([id,text])=>id!==action && text.trim())) return true;
        warning.hidden=false;
        error.textContent="还有未插入的内容。可返回原命令继续编辑，或勾选放弃后重试。";
        return false;
    }
    source.oninput=()=>{discard.checked=false;warning.hidden=true;};
    function close(done=false) {
        if (!dialog.open || composing || !done && !safeToLeave()) return;
        dialog.close();
        dialog.remove();
        resume(done);
    }
    function run(action,fields) {
        if (!dialog.open || composing || !safeToLeave(action)) return;
        try { apply(action,fields); }
        catch(e) { error.textContent=e.message||String(e);return; }
        close(true);
    }
    function select(next) {
        if (!items.length) return;
        list.children[index]?.setAttribute("aria-selected","false");
        index=(next+items.length)%items.length;
        const current=list.children[index];
        current.setAttribute("aria-selected","true");
        input.setAttribute("aria-activedescendant",current.id);
        current.scrollIntoView({block:"nearest"});
    }
    function open(item) {
        if (!item || composing) return;
        if (!["code","math"].includes(item.id)) return run(item.id);
        detail=item.id;
        discard.checked=false;warning.hidden=true;
        title.textContent="插入"+item.label;
        source.placeholder=detail==="math"?"LaTeX 源码，无需 $$":"请输入代码";
        source.setAttribute("aria-label",source.placeholder);
        source.value=drafts[detail]??"";
        language.hidden=detail!=="code";
        menu.hidden=literal.hidden=true;
        form.hidden=back.hidden=submit.hidden=false;
        error.textContent="";
        source.focus();
    }
    function update() {
        error.textContent="";
        items=matches(row,input.value);
        index=0;
        list.replaceChildren();
        input.removeAttribute("aria-activedescendant");
        hint.textContent=items.length?"↑ ↓ 选择 · Enter 应用"+(prefix?" · Esc 保留输入":""):
            prefix?"没有匹配命令，按 Enter 保留输入。":"没有匹配命令，请换个关键词。";
        for (const [i,item] of items.entries()) {
            const button=append(list,"button","liveSlashChoice"+i);
            button.dataset.action=item.id;
            button.setAttribute("role","option");
            button.tabIndex=-1;
            append(button,"span",null,item.label);
            append(button,"small",null,item.hint);
            button.onclick=()=>open(item);
        }
        select(0);
    }
    function showMenu() {
        if (composing) return;
        if (detail) drafts[detail]=source.value;
        detail=undefined;
        title.textContent="块命令";
        form.hidden=back.hidden=submit.hidden=true;
        menu.hidden=false;
        literal.hidden=!prefix;
        error.textContent="";
        input.focus();
        input.select();
        select(index);
    }
    function escape() {
        if (composing) return;
        if (detail) showMenu();
        else if (prefix) literal.click();
        else close();
    }
    cancel.onclick=()=>close();
    dialog.oncancel=e=>{e.preventDefault();escape();};
    back.onclick=showMenu;
    literal.onclick=()=>run("literal",{text:prefix+input.value});
    submit.onclick=()=>run(detail,{source:source.value,language:language.value});
    dialog.addEventListener("compositionstart",()=>{composing=true;});
    dialog.addEventListener("compositionend",e=>{composing=false;if(e.target===input)update();});
    input.oninput=()=>{
        if (composing) return;
        if (prefix && (input.value===" " || input.value==="/")) return literal.click();
        update();
    };
    dialog.onkeydown=e=>{
        if (composing || e.isComposing || e.keyCode===229) return;
        const key=e.key;
        if (key==="Escape") {e.preventDefault();escape();return;}
        if (detail && key==="Enter" && (e.ctrlKey || e.metaKey)) {e.preventDefault();submit.click();return;}
        if (e.target!==input || e.ctrlKey || e.metaKey || e.altKey) return;
        if (key==="ArrowDown" || key==="ArrowUp") select(index+(key==="ArrowDown"?1:-1));
        else if (key==="Enter") {
            if (items.length) open(items[index]);
            else if (prefix) literal.click();
        } else if (key==="Backspace" && !input.value) close();
        else return;
        e.preventDefault();
    };
    dialog.showModal();
    update();
    showMenu();
}
