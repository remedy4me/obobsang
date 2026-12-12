// Loaded by the isolated X11 smoke harness. Keys and clipboard data originate
// in another process. No synthetic paste/copy events are fired in this test.
(async()=>{
    const el=id=>document.getElementById(id);
    const win=window.__TAURI__.window.getCurrentWindow();
    const done=error=>window.__TAURI__.core.invoke("finish",{error});
    const active=()=>el("reader").querySelector('[contenteditable="true"]');
    const wait=async(step,ready)=>{
        for (let i=0;i<230;i++) {
            if (ready()) return;
            await new Promise(r=>setTimeout(r,50));
        }
        throw Error([step,el("message")?.textContent,active()?.innerHTML,el("liveReason")?.textContent].join(" / "));
    };
    function select() {
        active().focus();
        getSelection().selectAllChildren(active());
    }
    try {
        await wait("ready",()=>el("status").textContent==="本地工作区");
        const id="20261023113208-clipsys", p="20261023113209-clipsys";
        const plain="20261023113210-clipsys";
        const doc={ID:id,Type:"NodeDocument",Spec:"2",Properties:{id,title:"系统剪贴板"},
            Children:[{ID:p,Type:"NodeParagraph",Properties:{id:p},Children:[{Type:"NodeText",Data:"正文"}]},
                      {ID:plain,Type:"NodeParagraph",Properties:{id:plain},Children:[{Type:"NodeText",Data:"替换"}]}]};
        const files=new DataTransfer();
        files.items.add(new File([JSON.stringify(doc)],id+".sy"));
        el("files").files=files.files;
        el("files").dispatchEvent(new Event("change"));
        await wait("import",()=>!el("editor").inert && el("title").value==="系统剪贴板" && !el("liveOpen").hidden);
        el("liveOpen").click();
        await wait("focus",active);
        select();
        await win.setTitle("OB-PASTE-HTML");
        await wait("html",()=>active()?.querySelector("strong")?.textContent==="跨程序");
        // Leave the auto-save time to pass before the next native shortcut.
        await wait("saved",()=>el("status").textContent.includes("已保存"));
        select();
        let copied=false;
        document.addEventListener("copy",()=>{copied=true;},{once:true});
        await win.setTitle("OB-COPY-HTML");
        await wait("copy",()=>copied);
        // Plain text inherits the formatting at the target, so use the second
        // unstyled paragraph instead of replacing the selected bold run.
        const row=el("reader").querySelector('[data-block="'+plain+'"]');
        row.click();
        await wait("next",()=>active()===row);
        select();
        await win.setTitle("OB-PASTE-TEXT");
        await wait("plain",()=>active()?.textContent==="中文测试 Ω" && !active().querySelector("strong")
            && el("reader").querySelector("strong")?.textContent==="跨程序");
        await wait("persist",()=>el("status").textContent.includes("已保存"));
        await done("");
    } catch (e) {await done(String(e)+" "+e.stack);}
})();
