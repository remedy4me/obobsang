(async()=>{
    const el=id=>document.getElementById(id);
    const click=id=>el(id).click();
    const check=(v,label)=>{if(!v)throw Error([label,el("status")?.textContent,el("mdStatus")?.textContent,el("message")?.textContent].join(" / "));};
    const wait=async(label,predicate)=>{
        for(let i=0;i<300;i++){
            if(predicate())return;
            await new Promise(r=>setTimeout(r,50));
        }
        check(false,label);
    };
    const finish=error=>window.__TAURI__.core.invoke("finish",{error});
    const ready=count=>el("mdTransfer")?.open&&!el("mdTransfer").inert&&!el("mdApply").disabled && el("mdPages").children.length===count;
    const selected=()=>el("mdFiles").querySelectorAll("input:checked").length;
    try{
        await wait("bootstrap",()=>el("book").options.length>1&&el("status").textContent==="本地工作区");
        click("workspace");
        el("name").value=window.mdTreeFixture;
        click("mdFolder");
        await wait("import",()=>el("mdTransfer")?.open);
        check(el("mdPath").value===window.mdTreeFixture,"initial path");
        click("mdWrap");
        click("mdPreview");
        await wait("folder plan",()=>ready(2));
        check(el("mdCount").textContent.includes("3 处")&&!selected(),"preview links");
        click("mdToggle");
        check(selected()===1,"opt in");
        click("mdWrap");
        check(el("mdApply").disabled,"stale preview");
        click("mdWrap");
        click("mdPreview");
        await wait("scope",()=>ready(2));
        check(!selected(),"reset");
        click("mdToggle");click("mdApply");
        await wait("imported",()=>!el("mdTransfer")&&!el("editor").inert&&el("title").value==="Paper");
        click("export");
        await wait("export",()=>el("webExport")?.open);
        el("webFormat").value="mdzip";
        el("webFormat").dispatchEvent(new Event("change"));
        click("webSave");
        await wait("export plan",()=>ready(2));
        click("mdToggle");click("mdDescendants");
        await wait("single",()=>ready(1));
        check(!selected(),"export selection reset");
        click("mdDescendants");
        await wait("tree",()=>ready(2));
        click("mdToggle");click("mdApply");
        await wait("zip",()=>!el("mdTransfer")&&el("message").textContent.includes(".zip"));
        await finish("");
    }catch(error){await finish(String(error)+" "+error.stack);}
})();
