// Real WebView controls. Always run with an isolated profile.
(async()=>{
    const el=id=>document.getElementById(id);
    const finish=error=>window.__TAURI__.core.invoke("finish",{error});
    const check=(ok,msg)=>{if(!ok)throw Error(msg+" / "+el("message")?.textContent);};
    const bounds=item=>item.getBoundingClientRect();
    const key=(item,key,extra={})=>item.dispatchEvent(new KeyboardEvent("keydown",{
        key,cancelable:true,bubbles:true,...extra}));
    const wait=async(label,ready)=>{
        for (let i=0;i<250;i++){
            if(ready())return;
            await new Promise(resolve=>setTimeout(resolve,40));
        }
        check(false,label+" at "+innerWidth+"x"+innerHeight);
    };
    const frame=()=>new Promise(resolve=>requestAnimationFrame(()=>requestAnimationFrame(resolve)));
    const type=(item,text)=>{
        item.value=text;
        item.dispatchEvent(new Event("input",{bubbles:true}));
    };
    try {
        const [width,height]=window.testWindowSize;
        await wait("start and resize",()=>el("status").textContent==="本地工作区" &&
            innerWidth===width && innerHeight===height);
        el("new").click();
        await wait("new note",()=>!el("editor").hidden && !el("editor").inert);
        const title=el("title");
        type(title,"标题 A\nB");
        check(title.value==="标题 AB","single logical title");
        const name="一次跨语言笔记整理和检索的实测记录 ".repeat(4);
        type(title,name);
        await frame();
        check(title.clientHeight>parseFloat(getComputedStyle(title).lineHeight)*1.8,"wrap title");
        check(bounds(el("body")).height>height*.26,"body space after title");
        type(el("body"),"正文输入");
        await wait("autosave",()=>el("status").textContent.includes("已保存"));
        for (const id of ["noteMore","editMore","spaceMore"]) {
            const button=el(id),menu=el(id+"List");
            key(button,"ArrowDown");
            check(menu.contains(document.activeElement),id+" initial focus");
            const rect=bounds(menu);
            check(rect.width>90 && rect.left>=0 && rect.top>=0 && rect.right<=innerWidth &&
                rect.bottom<=innerHeight,id+" within window");
            const rows=[...menu.children].filter(item=>!item.hidden && !item.disabled);
            key(document.activeElement,"End");
            check(document.activeElement===rows.at(-1),id+" last");
            key(document.activeElement,"ArrowDown");
            check(document.activeElement===rows[0],id+" wrap");
            key(document.activeElement,"Escape");
            check(!menu.getClientRects().length && document.activeElement===button,id+" dismiss");
        }
        const before=bounds(el("items")).width;
        key(document.activeElement,"B",{altKey:true,shiftKey:true,code:"KeyB",isComposing:true});
        check(bounds(el("items")).width>0,"do not interrupt IME");
        el("sidebarToggle").click();
        await frame();
        check(!el("items").getClientRects().length && el("sidebarToggle").getAttribute("aria-expanded")==="false",
            "sidebar collapsed");
        el("paletteOpen").click();
        await wait("search command",()=>el("command-search"));
        check(!!el("command-duplicate") && !!el("command-manageTags") && !el("command-original"),
            "grouped actions preserve eligibility");
        el("command-search").click();
        await wait("search visible",()=>document.activeElement===el("search") && bounds(el("items")).width===before);
        el("sidebarToggle").click();
        key(document.activeElement,"k",{ctrlKey:true,code:"KeyK"});
        check(document.activeElement===el("search") && el("search").getClientRects().length,"keyboard search expands sidebar");
        check(document.documentElement.scrollWidth<=innerWidth,"no horizontal page overflow");
        check(title.value===name && el("body").value==="正文输入","keep title and body");
        await finish("");
    }catch(e){await finish(String(e));}
})();
