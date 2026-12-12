// The disposable database created by runCreateDatabaseSmoke has two mirrors
// and a blank select field. The imported guide's own AVs remain untouched.
window.runFieldChangeSmoke=async (el,input,wait)=>{
    const ready=()=>el("database").open&&!el("database").inert&&!el("editor").inert;
    const check=(value,label)=>{
        if(!value)throw Error("AV field change "+label+" / "+
            (el("fieldReviewError")?.textContent||el("avOptionError")?.textContent||
             el("avFieldsError")?.textContent||el("tableError").textContent));
    };
    async function open(index=1){
        const buttons=[...el("reader").querySelectorAll("button[data-av-file]")].filter(b=>b.textContent.includes("联测共享库"));
        check(buttons.length===2,"mirrors");
        buttons[index].click();
        await wait("open shared database",ready);
    }
    async function close(){
        el("tableClose").click();
        await wait("close shared database",()=>!el("database").open);
    }
    const cell=()=>el("tableRows").querySelector(".av-choice");
    function editField(selector){
        el("tableFieldsOpen").click();
        const rows=[...el("avFieldsRows").children];
        const find=name=>rows.find(row=>row.querySelector("input[type=text]").value===name);
        check(find("事项").querySelector(".av-field-drop").disabled,"primary guard");
        find("状态").querySelector(selector).click();
        check(el("fieldReview")?.open,"review");
    }
    async function preview(){
        el("fieldReviewPreview").click();
        await wait("review field changes",()=>!el("fieldReviewDetails").hidden||el("fieldReviewError").textContent);
        check(!el("fieldReviewApply").hidden&&el("fieldReviewApply").disabled,"preview "+el("fieldReviewDetails").textContent);
    }
    async function apply(){
        el("fieldReviewCheck").click();
        el("fieldReviewApply").click();
        await wait("apply field changes",()=>!el("fieldReview")&&ready()&&!el("avFieldsDialog")&&!el("avOptionsDialog")||el("fieldReviewError")?.textContent);
        check(!el("fieldReview")&&!el("tableError").textContent,"apply");
    }
    await open();
    for(const label of ["计划中","已排期"]){
        el("tableOptionsOpen").click();
        el("avOptionAdd").click();
        input("avOptionName",label);
        el("avOptionSave").click();
        await wait("add test option",()=>!el("avOptionsDialog")&&ready()||el("avOptionError")?.textContent);
        check(!el("avOptionsDialog"),"add");
    }
    cell().click();
    el("avChoiceOptions").querySelector("input[value='计划中']").click();
    el("avChoiceApply").click();
    await wait("choose option",()=>cell().textContent==="计划中"&&!el("tableSave").disabled);
    el("tableSave").click();
    await wait("persist choice",()=>!el("database").open);
    await open();
    el("tableOptionsOpen").click();
    el("avOptionsList").querySelector("[data-name='计划中']").click();
    el("avOptionMerge").click();
    check(el("fieldReviewTarget").value==="已排期","target");
    await preview();
    el("fieldReviewRemove").click();
    check(el("fieldReviewApply").hidden,"changing scope invalidates review");
    await preview();
    await apply();
    check(cell().textContent==="已排期","merged");
    editField(".av-field-kind");
    check(el("fieldReviewTarget").value==="mSelect","select to multi");
    await preview();
    await apply();
    check(cell().dataset.kind==="mSelect"&&cell().textContent==="已排期","converted");
    editField(".av-field-drop");
    await preview();
    check(el("fieldReviewDetails").textContent.includes("删除 1 个已存单元格"),"cell count");
    await apply();
    check(!cell() && !el("tableHeads").textContent.includes("状态"),"dropped");
    await close();
    await open(0);
    check(!cell() && el("tableRows").querySelector('input[aria-label="事项"]').value==="联测共享行","intact primary in second mirror");
    await close();
};
