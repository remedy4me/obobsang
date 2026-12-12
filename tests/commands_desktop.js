// Run only with the dedicated smoke binary and an empty temporary profile.
(async()=>{
    const el=id=>document.getElementById(id);
    const done=error=>window.__TAURI__.core.invoke("finish",{error});
    const check=(ok,label)=>{if (!ok) throw Error(label+" / "+el("message")?.textContent);};
    async function wait(label,ready) {
        for (let i=0;i<260;i++) {
            if (ready()) return;
            await new Promise(resolve=>setTimeout(resolve,40));
        }
        check(false,label);
    }
    function type(id,value) {
        el(id).value=value;
        el(id).dispatchEvent(new Event("input",{bubbles:true}));
    }
    const press=(target,key,opts={})=>target.dispatchEvent(new KeyboardEvent("keydown",{
        key,bubbles:true,cancelable:true,...opts}));
    const open=(opts={})=>press(document.activeElement,"P",{shiftKey:true,altKey:true,code:"KeyP",...opts});
    const dialog=el("commandPalette"), q=el("commandQuery"), list=el("commandOptions");
    const selected=()=>list.querySelector('[aria-selected="true"]');
    try {
        await wait("loading",()=>el("status").textContent==="本地工作区");
        open({isComposing:true});
        check(!dialog.open,"IME shortcut");
        open();
        check(dialog.open && document.activeElement===q && list.children.length>4,"open palette");
        check(!el("command-pop") && !el("command-remove"),"no document");
        press(q,"ArrowUp");
        check(selected()===list.lastElementChild,"wrap to bottom");
        press(q,"ArrowDown");
        check(selected()===list.firstElementChild,"wrap to top");
        type("commandQuery","完全不存在的命令");
        press(q,"Enter");
        check(!selected() && dialog.open && !el("commandEmpty").hidden,"empty results");
        type("commandQuery","new note");
        check(selected()?.id==="command-new","rank new note");
        press(q,"Enter",{isComposing:true});
        check(dialog.open && el("editor").hidden,"IME enter");
        press(q,"Enter");
        await wait("create",()=>!dialog.open && !el("editor").hidden && !el("editor").inert);
        const body=el("body");
        body.focus();
        type("body","保留正文选区");
        body.setSelectionRange(2,4,"backward");
        open();
        check(selected().id==="command-new" && !!el("command-pop"),"history and document scope");
        el("commandCancel").click();
        check(document.activeElement===body && body.selectionStart===2 && body.selectionEnd===4 &&
            body.selectionDirection==="backward","selection on close");
        open();
        type("commandQuery","find in doc");
        check(selected().id==="command-findOpen","partial search");
        el("findOpen").disabled=true;
        press(q,"Enter");
        el("findOpen").disabled=false;
        check(!dialog.open && el("message").textContent.includes("不可用"),"stale control");
        el("paletteOpen").click();
        type("commandQuery","搜索笔记");
        selected().firstElementChild.click();
        check(document.activeElement===el("search"),"focus search from clicked row");
        open();
        check(selected().id==="command-search" && selected().querySelector("small"),"recent selection");
        el("commandCancel").click();
        await wait("save",()=>el("status").textContent.includes("已保存"));
        check(body.value==="保留正文选区","draft");
        el("appearance").click();
        await wait("open other modal",()=>document.querySelector("dialog[open]"));
        open();
        check(!dialog.open,"no nested palette");
        await done("");
    } catch (e) {await done(String(e)+" "+e.stack);}
})();
