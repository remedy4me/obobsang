// One search session belongs to the current modal. An old response, even
// a rejection after close, cannot select a stale target or change the error.
export function suggestions(api,origin,kind,receive) {
    let timer,serial=0,opened=false,closed=false;
    return {
        search(query,delay=140) {
            if (closed) return;
            const version=++serial;
            clearTimeout(timer);
            receive({loading:true});
            timer=setTimeout(async()=>{
                opened=true;
                try {
                    const {items}=await api("full_search",{request:{...origin,inline:kind,query}});
                    if (version===serial) receive({items});
                } catch (e) {
                    if (version===serial) receive({error:e.message||String(e)});
                }
            },delay);
        },
        cancel() {
            clearTimeout(timer);
            serial++;
            if (opened && !closed) api("cancel_search").catch(()=>{});
            closed=true;
        }
    };
}

const labels={formula:"行内公式",reference:"块引用",tag:"标签",link:"链接"};
const kinds={NodeDocument:"文档",NodeParagraph:"段落",NodeHeading:"标题",NodeList:"列表",
    NodeListItem:"列表项",NodeCodeBlock:"代码",NodeBlockquote:"引述",NodeTable:"表格",NodeMathBlock:"公式"};
function element(parent,tag,id,text) {
    const el=document.createElement(tag);
    if (id) el.id=id;
    if (text) el.textContent=text;
    parent.append(el);
    return el;
}
function field(parent,id,text,value="",placeholder="") {
    const wrap=element(parent,"label",null,text);
    const input=element(wrap,"input",id);
    input.type="text";input.autocomplete="off";input.spellcheck=false;
    input.placeholder=placeholder;
    input.value=value;
    return input;
}
export function openPicker({api,origin,kind,old,seed,apply,jump,resume,renderMark}) {
    if (document.getElementById("liveObjectDialog")) return;
    const ref=kind==="reference",tag=kind==="tag",math=kind==="formula";
    let timer;
    const panel=element(document.body,"dialog","liveObjectDialog");
    const header=element(panel,"header");
    element(header,"h3","liveObjectTitle",(old?"编辑":"插入")+labels[kind]);
    panel.setAttribute("aria-labelledby","liveObjectTitle");
    if (old && ref) {
        const visit=element(header,"button","liveObjectVisit","跳转到原引用");
        visit.onclick=()=>{close("jump");jump(old.target);};
    }
    let input,subtype,text,url,title,status,results,chosen,selected,search;
    let entries=[],index=-1,composing=false,manual=!!(old?.subtype==="s" || seed);
    if (ref||tag) {
        input=field(panel,"liveObjectQuery",tag?"标签名":"搜索当前工作空间",
            tag ? old?.text??seed : old?.target??seed,
            tag?"可用 / 分层，无需井号":"文档名、块内容、别名、块 ID 或思源链接");
        status=element(panel,"small","liveObjectStatus");
        status.setAttribute("role","status");
        results=element(panel,"div","liveObjectResults");
        if (ref) {
            chosen=element(panel,"small","liveObjectTarget");
            const row=element(panel,"div","liveObjectAnchor");
            subtype=element(row,"select","liveObjectSubtype");
            subtype.setAttribute("aria-label","锚文本类型");
            subtype.append(new Option("动态引用","d"),new Option("静态引用","s"));
            subtype.value=old?.subtype ?? (seed?"s":"d");
            text=field(row,"liveObjectText","显示文字",old?.text??seed);
            let staticText=text.value;
            text.oninput=()=>{manual=true;staticText=text.value;};
            subtype.onchange=()=>{
                if (subtype.value==="s" && manual) text.value=staticText;
                sync();
            };
        }
    } else if (math) {
        input=field(panel,"liveObjectText","行内 LaTeX 源码",old?.text??seed,"无需两侧的 $");
        const preview=element(panel,"div","liveObjectMathPreview");
        input.oninput=()=>{
            clearTimeout(timer);
            timer=setTimeout(()=>{
                if (!panel.open || composing) return;
                preview.replaceChildren();
                if (input.value.trim() && input.value.length<=32768) preview.append(renderMark({
                    Type:"NodeTextMark",TextMarkType:"inline-math",TextMarkInlineMathContent:input.value
                }));
            },160);
        };
        input.oninput();
    } else {
        text=field(panel,"liveObjectText","显示文字",old?.text??seed);
        url=field(panel,"liveObjectHref","链接地址",old?.href??"","https://、http://、mailto:、siyuan://blocks/");
        title=field(panel,"liveObjectLinkTitle","标题（可选）",old?.title);
        input=text.value ? url : text;
        element(panel,"small",null,"仅保存地址，不打开外部网站。");
    }
    const error=element(panel,"div","liveObjectError");
    error.setAttribute("role","alert");
    const footer=element(panel,"footer");
    if (old) {
        const plain=element(footer,"button","liveObjectPlain","转为普通文字");
        plain.onclick=()=>save({kind:"text",text:old.text});
        const remove=element(footer,"button","liveObjectRemove","删除");
        remove.onclick=()=>{
            if (remove.dataset.confirm==="yes") return save({kind:"remove"});
            remove.dataset.confirm="yes";
            remove.textContent="确认删除";
            error.textContent="将删除此处的"+labels[kind]+"和显示文字，不影响目标。";
        };
    }
    const cancel=element(footer,"button","liveObjectCancel","取消");
    const confirm=element(footer,"button","liveObjectApply",old?"应用":"插入");
    function close(reason) {
        if (!panel.open) return;
        clearTimeout(timer);
        search?.cancel();
        panel.close();
        panel.remove();
        if (reason!=="jump") resume(reason==="saved");
    }
    function save(value) {
        if (!panel.open || composing) return;
        try { apply(value); }
        catch(e) {error.textContent=e.message||String(e);return;}
        close("saved");
    }
    cancel.onclick=()=>close("cancel");
    panel.oncancel=e=>{e.preventDefault();if(!composing)close("cancel");};
    confirm.onclick=()=>{
        if (ref && selected) save({kind,target:selected.id,text:text.value.trim(),subtype:subtype.value});
        else if (tag) save({kind,text:input.value.trim()});
        else if (math) save({kind,text:input.value});
        else if (!ref) save({kind,text:text.value.trim()||url.value.trim(),href:url.value.trim(),title:title.value});
    };
    function sync() {
        if (!ref) return;
        chosen.textContent=selected ? "目标块 "+selected.id : "请从搜索结果中选择目标块。";
        confirm.disabled=!selected;
        text.readOnly=subtype.value==="d";
        text.title=text.readOnly ? "重新打开时会随目标内容更新" : "随笔记保存的固定文字";
        if (text.readOnly || !manual) text.value=selected?.text??"";
    }
    function choose(i) {
        const entry=entries[i];
        if (!entry) return;
        selected=entry;
        if (tag) input.value=entry.text;
        if (index!==-1) results.children[index]?.setAttribute("aria-pressed","false");
        index=i;
        const button=results.children[index];
        button.setAttribute("aria-pressed","true");
        button.scrollIntoView({block:"nearest"});
        sync();
    }
    function populate({items=[],loading,error:failure}) {
        entries=items;
        selected=undefined;
        index=-1;
        results.replaceChildren();
        results.hidden=!items.length;
        status.textContent=loading?"正在查找…":failure?failure:items.length
            ? "↑ ↓ 选择 · Enter 应用 · 最多显示 "+(tag?40:32)+" 项"
            :tag?"没有匹配的标签，可直接输入新标签。":"没有可引用的匹配块。目标需有唯一块 ID。";
        for(const [i,entry] of items.entries()) {
            const button=element(results,"button");
            button.setAttribute("aria-pressed","false");
            if (ref) button.dataset.block=entry.id;
            element(button,"b",null,entry.text);
            element(button,"small",null,tag ? entry.count+" 处" :
                [kinds[entry.kind]||entry.kind,entry.book,entry.path||entry.title,entry.id].join(" · "));
            button.onclick=()=>{choose(i);input.focus({preventScroll:true});};
        }
        if (ref && items.length && input.value.trim()) choose(0);
        else sync();
    }
    if (ref||tag) {
        search=suggestions(api,origin,kind,populate);
        input.oninput=()=>{if (!composing) search.search(input.value);};
    }
    panel.addEventListener("compositionstart",()=>{composing=true;});
    panel.addEventListener("compositionend",e=>{
        composing=false;
        if (e.target===input) input.oninput?.();
    });
    panel.onkeydown=e=>{
        if (composing || e.isComposing || e.keyCode===229) return;
        if (e.target===input && entries.length && ["ArrowDown","ArrowUp"].includes(e.key)) {
            e.preventDefault();
            choose(e.key==="ArrowDown"?Math.min(index+1,entries.length-1):index<=0?entries.length-1:index-1);
        } else if (e.key==="Enter" && e.target.tagName==="INPUT") {
            e.preventDefault();
            confirm.click();
        }
    };
    panel.showModal();
    input.focus();
    input.select();
    search?.search(input.value,0);
}
