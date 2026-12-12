// Run after runCreateDatabaseSmoke in the temporary guide copy.
window.runManageViewSmoke=async (el,input,wait)=>{
    const mirrors=()=>[...el("reader").querySelectorAll("button[data-av-file]")].filter(btn=>btn.textContent.includes("联测共享库"));
    const ready=()=>el("database").open && !el("database").inert && !el("editor").inert;
    const chooser=el("tableView");
    const check=(ok,step)=>{
        if(!ok)throw Error("AV manage "+step+" "+(el("manageViewError")?.textContent||el("tableError").textContent));
    };
    const close=async()=>{
        el("tableClose").click();
        await wait("close managed database",()=>!el("database").open&&!el("editor").inert);
    };
    const open=async index=>{
        mirrors()[index].click();
        await wait("open managed database",ready);
    };
    async function manage(kind,title){
        check(!el("manageViewOpen").hidden,"entry");
        el("manageViewOpen").click();
        check(el("manageViewDialog")?.open,"dialog");
        el("manageViewKind").value=kind;
        el("manageViewKind").dispatchEvent(new Event("change"));
        if(title)input("manageViewTitle",title);
        if(kind==="move")check(el("manageViewAfter").value==="","move to first");
        el("manageViewPreview").click();
        await wait("preview "+kind,()=>!el("manageViewReview").hidden || el("manageViewError").textContent);
        check(!el("manageViewReview").hidden && el("manageViewReview").textContent.includes("保留全部 1 行"),"preview");
        if(kind==="delete"){
            check(el("manageViewApply").disabled,"confirmation gate");
            el("manageViewConfirm").click();
        }
        check(!el("manageViewApply").disabled,"apply ready");
        el("manageViewApply").click();
        await wait("apply "+kind,()=>!el("manageViewDialog")&&ready() || el("manageViewError")?.textContent);
        check(!el("manageViewDialog") && !el("tableError").textContent,"apply "+kind);
    }
    await open(1);
    const first=chooser.value;
    await manage("duplicate","联测副本");
    const copy=chooser.value;
    check(copy!==first && chooser.options.length===3,"new view");
    await manage("move");
    check(chooser.options[0].value===copy,"reordered");
    await manage("rename","联测副本改名");
    check(chooser.options[0].textContent==="联测副本改名","renamed");
    await close();
    await open(0);
    check(chooser.options.length===2 && ![copy,first].includes(chooser.value),"other mirror unaffected");
    await close();
    await open(1);
    check(chooser.value===copy,"remembered");
    await manage("delete");
    check(chooser.value===first && chooser.options.length===2,"fallback");
    check(el("tableRows").querySelector('input[aria-label="事项"]').value==="联测共享行","retained rows");
    await close();
};
