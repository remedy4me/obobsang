// Exercise rows in the temporary "联测新库" before the mirror tests.
window.runRowFlowSmoke=async(el,input,wait)=>{
    const rows=()=>[...el("tableRows").querySelectorAll("tr[data-row]")];
    const ready=()=>!el("database").inert&&!el("avFilterDialog")?.open&&!el("avRowDialog");
    const check=(ok,step)=>{if(!ok)throw Error("row flow "+step+" / "+
        (el("avRowDialog")?.querySelector(".av-row-error")?.textContent||el("avFilterError")?.textContent||el("tableError").textContent));};
    const select=(node,value)=>{
        node.value=value;
        check(node.value===value,"missing "+value);
        node.dispatchEvent(new Event("change",{bubbles:true}));
    };
    const original=rows()[0].dataset.row;
    function menu(index){
        const handle=rows()[index]?.querySelector(".av-row-handle");
        check(handle,"row menu button");
        handle.click();
        check(el("avRowDialog")?.open,"row menu");
    }
    async function remove(index,cancel){
        menu(index);
        const before=rows().length;
        el("avRowRemove").click();
        await wait("preview detached row removal",()=>el("avRowConfirm")||el("avRowDialog")?.querySelector(".av-row-error")?.textContent);
        check(el("avRowConfirm")&&rows().length===before,"remove preview");
        el(cancel?"avRowCancel":"avRowConfirm").click();
        await wait("confirm or cancel row removal",()=>ready()&&rows().length===before-Number(!cancel));
    }
    menu(0);
    el("avRowCopy").click();
    await wait("copy detached row",()=>ready()&&rows().length===2);
    const copy=rows()[1].dataset.row;
    check(copy!==original&&rows()[1].querySelector("input").value==="联测首行","copy");
    menu(1);
    el("avRowUp").click();
    await wait("move copied row",()=>ready()&&rows()[0].dataset.row===copy);
    await remove(0,true);
    await remove(0,false);
    check(rows()[0].dataset.row===original,"original kept");
    el("tableFilterOpen").click();
    const leaf=el("avFilterRules").querySelector(".av-filter-rule");
    const field=leaf.querySelector(".av-filter-field");
    select(field,[...field.options].find(op=>op.textContent==="事项").value);
    select(leaf.querySelector(".av-filter-op"),"Contains");
    leaf.querySelector(".av-filter-value").value="联测";
    el("avFilterApply").click();
    await wait("set row filter",()=>ready()&&!el("tableAddForm").hidden);
    input("tableNewTitle","筛选外新增");
    el("tableAddRow").click();
    await wait("hidden row status",()=>ready()&&el("tableRowNotice").textContent.includes("已隐藏"));
    check(rows().length===1,"filter not retained");
    input("tableNewTitle","联测修改");
    el("tableAddRow").click();
    await wait("matching row",()=>ready()&&rows().length===2);
    const title=rows()[1].querySelector("input");
    title.value="修改后隐藏";
    title.dispatchEvent(new Event("input",{bubbles:true}));
    rows()[1].querySelector(".av-row-handle").click();
    check(!el("avRowDialog")&&el("tableError").textContent.includes("请先保存"),"draft guard");
    el("tableSave").click();
    await wait("saved row filtered out",()=>ready()&&rows().length===1&&el("tableRowNotice").textContent.includes("已隐藏"));
    el("tableFilterOpen").click();
    el("avFilterClear").click();
    el("avFilterApply").click();
    await wait("unhide saved rows",()=>ready()&&rows().length===3);
    check(rows()[1].querySelector("input").value==="筛选外新增"&&rows()[2].querySelector("input").value==="修改后隐藏","preserved titles");
    await remove(2,false);
    await remove(1,false);
    check(rows()[0].dataset.row===original,"restored test rows");
};
