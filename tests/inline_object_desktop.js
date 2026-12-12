// WebKit Range + real IPC + FTS + native revision. No URL is fetched.
window.runInlineObjectSmoke=async(el,wait)=>{
    const fixture=window.testObjects;
    const reader=el("reader"), [line,heading]=fixture.Children;
    const active=()=>reader.querySelector('[contenteditable="true"]');
    const previous=()=>el("items").querySelector('button[aria-current="true"]')?.textContent;
    const before=previous();
    const files=new DataTransfer();
    files.items.add(new File([JSON.stringify(fixture)],fixture.ID+".sy"));
    el("files").files=files.files;
    el("files").dispatchEvent(new Event("change"));
    const ready=()=>!el("editor").inert && el("status").textContent.includes("已保存");
    const first=()=>reader.querySelector('[data-block="'+line.ID+'"]');
    const modal=()=>el("liveObjectDialog")?.open;
    const token=kind=>first()?.querySelector('.liveToken[data-object="'+kind+'"]');
    const check=(ok,step)=>{
        if (!ok) throw Error([step,el("liveObjectError")?.textContent,el("message").textContent,el("liveReason").textContent].join(" / "));
    };
    const type=data=>{
        const event=new Event("beforeinput",{bubbles:true,cancelable:true});
        Object.defineProperties(event,{data:{value:data},inputType:{value:"insertText"}});
        active().dispatchEvent(event);
    };
    const input=(id,value,name="input")=>{
        el(id).value=value;
        el(id).dispatchEvent(new Event(name,{bubbles:true}));
    };
    const press=(node,key,args={})=>node.dispatchEvent(new KeyboardEvent("keydown",{key,bubbles:true,cancelable:true,...args}));
    const result=()=>el("liveObjectResults")?.querySelector('button[data-block="'+heading.ID+'"]');
    await wait("load object fixture",()=>ready() && el("title").value===fixture.Properties.title && first());
    first().dispatchEvent(new MouseEvent("dblclick",{bubbles:true,cancelable:true}));
    check(first()===active(),"edit object line");
    const range=document.createRange();
    range.setStart(active().querySelector("[data-live-run]").firstChild,1);
    range.collapse(true);
    getSelection().removeAllRanges();
    getSelection().addRange(range);
    type("(");type("(");
    check(modal(),"automatic reference dialog");
    input("liveObjectQuery",heading.Properties.alias);
    await wait("find heading by alias",()=>result() && !el("liveObjectApply").disabled);
    input("liveObjectQuery","siyuan://blocks/"+heading.ID);
    check(el("liveObjectApply").disabled,"do not use stale result");
    await wait("find heading by ID",()=>result() && !el("liveObjectApply").disabled);
    const query=el("liveObjectQuery");
    query.dispatchEvent(new Event("compositionstart",{bubbles:true}));
    press(query,"Enter");
    check(modal(),"IME candidate must not submit");
    query.dispatchEvent(new Event("compositionend",{bubbles:true}));
    await wait("lookup after composition",()=>result() && !el("liveObjectApply").disabled);
    press(query,"Enter");
    check(!modal() && token("reference")?.querySelector(".reference")?.dataset.target===heading.ID &&
        active().textContent==="前标题计划后","dynamic anchor");
    token("reference").querySelector(".reference").click();
    await wait("load reference edit",()=>modal() && result() && !el("liveObjectApply").disabled);
    input("liveObjectSubtype","s","change");
    input("liveObjectText","固定 & 链接");
    input("liveObjectSubtype","d","change");
    input("liveObjectSubtype","s","change");
    check(el("liveObjectText").value==="固定 & 链接","keep manual label");
    el("liveObjectApply").click();
    check(!modal() && token("reference").textContent==="固定 & 链接","static anchor");
    type("#项目/进度#");
    check(token("tag")?.textContent==="项目/进度","typed tag");
    token("tag").click();
    input("liveObjectQuery","项目/完成");
    el("liveObjectApply").click();
    check(token("tag").textContent==="项目/完成","edited tag");
    el("liveUndo").click();
    check(token("tag").textContent==="项目/进度","undo object edit");
    el("liveRedo").click();
    check(token("tag").textContent==="项目/完成","redo object edit");
    el("liveLink").click();
    input("liveObjectText","网站");
    input("liveObjectHref","javascript:void(0)");
    el("liveObjectApply").click();
    check(modal() && el("liveObjectError").textContent && !token("link"),"unsafe link refused");
    input("liveObjectHref","https://example.org/?a=1&b=2");
    el("liveObjectApply").click();
    check(!modal() && token("link")?.textContent==="网站","insert safe link");
    token("link").click();
    el("liveObjectRemove").click();
    check(modal() && token("link"),"remove asks first");
    el("liveObjectCancel").click();
    check(!modal() && token("link"),"cancel removal");
    press(active(),"s",{ctrlKey:true});
    await wait("save mark edits",()=>ready() && !el("liveUndo").disabled);
    const api=action=>window.__TAURI__.core.invoke("dispatch",{action});
    const {id}=await api({op:"open_link",link:"siyuan://blocks/"+line.ID});
    const {revision}=await api({op:"get",id});
    const {Children:[saved]}=await api({op:"document",id,revision});
    const [anchor,tag,link]=saved.Children.filter(n=>n.Type==="NodeTextMark");
    check(saved.Properties["custom-safe"]==="保留" && saved.Properties["custom-sy-tag-created"].includes("项目/完成") &&
        anchor.TextMarkBlockRefID===heading.ID && anchor.TextMarkBlockRefSubtype==="s" &&
        anchor.TextMarkTextContent==="固定 & 链接" && tag.TextMarkType==="tag" &&
        tag.TextMarkTextContent==="项目/完成" && link.TextMarkAHref==="https://example.org/?a=1&b=2","stored mark data");
    el("remove").click();
    await wait("retire object fixture",()=>!el("editor").inert && el("title").value!==fixture.Properties.title);
    const prior=[...el("items").querySelectorAll("button[aria-current]")].find(b=>b.textContent===before);
    if (prior && before!==previous()) {
        prior.click();
        await wait("return after object fixture",()=>!el("editor").inert && previous()===before);
    }
};
