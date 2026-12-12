// WebKit, editor IPC and native IDs in the disposable desktop profile.
window.runSlashSmoke=async(el,wait)=>{
    const fixture=window.testSlash, reader=el("reader");
    const previous=()=>el("items").querySelector('button[aria-current="true"]')?.textContent;
    const before=previous();
    const files=new DataTransfer();
    files.items.add(new File([JSON.stringify(fixture)],fixture.ID+".sy"));
    el("files").files=files.files;
    el("files").dispatchEvent(new Event("change"));
    const active=()=>reader.querySelector('[contenteditable="true"]');
    const key=i=>fixture.Children[i].ID;
    const row=i=>reader.querySelector('[data-block="'+key(i)+'"]');
    const ready=()=>!el("editor").inert && el("status").textContent.includes("已保存");
    const menu=()=>el("liveSlashDialog")?.open;
    function check(ok,step){
        if (!ok) throw Error([step,el("liveSlashError")?.textContent,el("liveReason").textContent,
            el("message").textContent,active()?.textContent].join(" / "));
    }
    function caret(i,at=0) {
        if (!active()) row(i).dispatchEvent(new MouseEvent("dblclick",{bubbles:true,cancelable:true}));
        else if (active()!==row(i)) row(i).click();
        check(active()===row(i),"slash anchor "+i);
        const range=document.createRange();
        range.setStart(active().querySelector("[data-live-run]").firstChild,at);
        range.collapse(true);
        getSelection().removeAllRanges();
        getSelection().addRange(range);
    }
    function type(data) {
        const e=new Event("beforeinput",{bubbles:true,cancelable:true});
        Object.defineProperties(e,{data:{value:data},inputType:{value:"insertText"}});
        active().dispatchEvent(e);
    }
    const press=(node,key,extra={})=>node.dispatchEvent(new KeyboardEvent("keydown",{key,bubbles:true,cancelable:true,...extra}));
    function filter(text) {
        const input=el("liveSlashFilter");
        input.value=text;
        input.dispatchEvent(new Event("input",{bubbles:true}));
        return input;
    }
    function choose(id) {
        el("liveSlash").click();
        check(menu(),"toolbar opens "+id);
        const input=filter(id);
        check(el("liveSlashChoice0")?.dataset.action===id,"filter "+id);
        press(input,"Enter");
    }
    await wait("load slash fixture",()=>ready() && el("title").value===fixture.Properties.title && row(0));
    caret(0);
    type("/");
    check(menu(),"slash prompt");
    const input=el("liveSlashFilter");
    input.dispatchEvent(new Event("compositionstart",{bubbles:true}));
    filter("标题");
    press(input,"Enter");
    check(menu() && row(0).localName==="p","slash IME");
    input.dispatchEvent(new Event("compositionend",{bubbles:true}));
    press(input,"ArrowDown");
    press(input,"Enter");
    check(!menu() && active()===row(0) && row(0).localName==="h2" && row(0).querySelector("strong") &&
        row(0).querySelector(".reference")?.dataset.target===key(1),"heading identity");
    el("liveUndo").click();
    check(row(0).localName==="p","undo heading");
    el("liveRedo").click();
    check(row(0).localName==="h2","redo heading");
    caret(1);
    type("／");
    press(filter("noncommand"),"Escape");
    check(active().textContent==="／noncommand继续","escape restores literal");
    el("liveUndo").click();
    check(active().textContent==="继续","undo literal");
    choose("code");
    el("liveSlashApply").click();
    check(menu() && el("liveSlashError").textContent,"empty code rejected");
    el("liveSlashLanguage").value="rust";
    el("liveSlashSource").value='let s = "<img src=x>";';
    press(el("liveSlashSource"),"Enter",{ctrlKey:true});
    const code=row(1).previousElementSibling;
    check(!menu() && code.localName==="pre" && code.dataset.language==="rust" && !code.querySelector("img")
        && code.textContent.includes("<img src=x>"),"safe code");
    choose("math");
    el("liveSlashSource").value="x < y \\le 2";
    el("liveSlashApply").click();
    const math=row(1).previousElementSibling;
    check(math!==code && !menu(),"display formula");
    choose("divider");
    const rule=row(1).previousElementSibling;
    check(rule.localName==="hr" && !menu(),"divider");
    type("再");
    check(row(1).textContent==="再继续","continue in anchor");
    caret(2);
    choose("quote");
    check(!!row(2).closest("blockquote"),"wrap quote");
    caret(3);
    choose("number");
    check(!!row(3).closest("ol"),"wrap ordered list");
    caret(4);
    choose("task");
    check(!!row(4).closest("li")?.querySelector('input[type="checkbox"]'),"wrap task");
    caret(5);
    press(active(),"/",{metaKey:true,altKey:true,code:"Slash"});
    check(menu(),"keyboard menu");
    press(filter("paragraph"),"Enter");
    check(row(5).localName==="p","convert to paragraph");
    press(active(),"s",{ctrlKey:true});
    await wait("save slash commands",()=>ready() && code.dataset.block && math.dataset.block && rule.dataset.block);
    const api=action=>window.__TAURI__.core.invoke("dispatch",{action});
    const {id}=await api({op:"open_link",link:"siyuan://blocks/"+key(0)});
    const {revision}=await api({op:"get",id});
    const {Children:n}=await api({op:"document",id,revision});
    check(n[0].HeadingLevel===2 && n[0].Properties["custom-safe"]==="保留" &&
        n[1].ID===code.dataset.block && n[1].Children[2].Data===code.textContent &&
        n[2].ID===math.dataset.block && n[2].Children[1].Data==="x < y \\le 2" &&
        n[3].ID===rule.dataset.block && n[4].ID===key(1) && n[4].Children[0].Data==="再继续" &&
        n[5].Type==="NodeBlockquote" && n[6].ListData.Typ===1 && n[7].ListData.Typ===3 &&
        n[8].Type==="NodeParagraph","stored slash changes");
    el("remove").click();
    await wait("retire slash fixture",()=>!el("editor").inert && el("title").value!==fixture.Properties.title);
    const prior=[...el("items").querySelectorAll("button[aria-current]")].find(b=>b.textContent===before);
    if (prior && before!==previous()) {
        prior.click();
        await wait("return after slash fixture",()=>!el("editor").inert && previous()===before);
    }
};
