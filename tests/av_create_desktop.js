// Runs in the temporary copy of the Chinese guide, after runFormulaSmoke.
window.runCreateDatabaseSmoke=async (el,input,wait)=>{
    const check=(ok,step)=>{
        if(!ok)throw Error("AV insert "+step+" "+(el("insertAvError")?.textContent||el("tableError").textContent));
    };
    const change=(id,value)=>{
        el(id).value=value;
        check(el(id).value===value,id);
        el(id).dispatchEvent(new Event("change"));
    };
    const ready=()=>el("database").open && !el("database").inert && !el("editor").inert;
    const closed=()=>!el("database").open && !el("editor").inert;
    async function open(){
        check(!el("insertDatabase").hidden,"insertion entry");
        el("insertDatabase").click();
        await wait("open insertion",()=>el("insertAvDialog")?.open);
    }
    async function submit(){
        el("insertAvSubmit").click();
        await wait("database insertion",()=>ready()&&!el("insertAvDialog") || el("insertAvError")?.textContent);
        check(!el("insertAvDialog") && ready(),"operation");
    }
    async function close(){
        el("tableClose").click();
        await wait("close inserted AV",closed);
    }
    const buttons=()=>[...el("reader").querySelectorAll("button[data-av-file]")];
    const count=buttons().length;
    await open();
    el("insertAvCancel").click();
    await wait("cancel insertion",()=>!el("insertAvDialog") && !el("editor").inert);
    check(buttons().length===count,"cancel");
    await open();
    input("insertAvName","联测新库");
    input("insertAvPrimary","事项");
    input("insertAvSelect","事项");
    el("insertAvSubmit").click();
    await wait("duplicate column",()=>el("insertAvError")?.textContent);
    input("insertAvSelect","状态");
    await submit();
    check(el("tableName").textContent==="联测新库" && !el("tableRows").rows.length,"blank");
    check(el("tableHeads").textContent.includes("事项") && el("tableHeads").textContent.includes("状态"),"fields");
    const first=el("tableView").value;
    input("tableNewTitle","联测首行");
    el("tableRenameDatabase").click();
    check(!el("insertAvDialog") && el("tableError").textContent,"unsaved guard");
    el("tableAddRow").click();
    await wait("add first row",()=>ready() && el("tableRows").rows.length===1);
    await window.runRowFlowSmoke(el,input,wait);
    el("tableRenameDatabase").click();
    input("insertAvName","联测共享库");
    await submit();
    check(el("tableName").textContent==="联测共享库","rename");
    input("tableViewName","联测复核");
    el("tableAddView").click();
    await wait("second view",()=>ready() && el("tableView").value!==first);
    const second=el("tableView").value;
    await close();
    const created=()=>buttons().filter(btn=>btn.textContent.includes("联测共享库"));
    check(created().length===1,"title");
    await open();
    change("insertAvMode","existing");
    await wait("database catalog",()=>el("insertAvFile").options.length && !el("insertAvSubmit").disabled);
    change("insertAvFile",created()[0].dataset.avFile);
    change("insertAvView",second);
    change("insertAvPosition","start");
    await submit();
    check(el("tableView").value===second,"independent view");
    const title=el("tableRows").querySelector('input[aria-label="事项"]');
    check(title.value==="联测首行","shared row");
    title.value="联测共享行";
    title.dispatchEvent(new Event("input"));
    el("tableSave").click();
    await wait("save via mirror",closed);
    check(created().length===2 && buttons()[0]===created()[0],"insert at start");
    created()[1].click();
    await wait("open original block",ready);
    check(el("tableView").value===first && el("tableRows").querySelector('input[aria-label="事项"]').value==="联测共享行","original follows mirror");
    await close();
};
