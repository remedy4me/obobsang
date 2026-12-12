// Run on the restored Books rows after runFilterSmoke. Clear the test rules
// before the subsequent calendar and relation scenarios.
window.runNestedFilterSmoke=async (el,input,wait)=>{
    const table="20240208155918-7wjzu7p",gallery="20250615173530-5yn6s87",title="20240208155918-gex3vhc";
    const host=()=>el("avFilterRules");
    const ready=view=>el("database").open&&!el("database").inert&&el("tableView").value===view&&!el("avFilterDialog")?.open;
    const check=(ok,label)=>{
        if(!ok)throw Error("AV nested "+label+" / "+(el("avFilterError")?.textContent||el("tableError").textContent));
    };
    function select(control,value){
        control.value=value;
        check(control.value===value,"missing "+value);
        control.dispatchEvent(new Event("change",{bubbles:true}));
    }
    async function open(){
        const button=el("reader").querySelector('button[data-block="20240208155914-zazoj5v"]');
        check(button,"Books block");
        button.click();
        await wait("nested filters open table",()=>ready(table));
    }
    function edit(){
        el("tableFilterOpen").click();
        check(el("avFilterDialog")?.open && host(),"open editor");
    }
    function text(row,value){
        select(row.querySelector(".av-filter-field"),title);
        select(row.querySelector(".av-filter-op"),"Contains");
        const field=row.querySelector(".av-filter-value");
        field.value=value;
        field.dispatchEvent(new Event("input",{bubbles:true}));
    }
    async function preview(count){
        el("avFilterPreview").click();
        await wait("preview recursive filters",()=>el("avFilterResult").textContent||el("avFilterError").textContent);
        check(el("avFilterResult").textContent.includes(count+" / 4"),"preview "+count);
        check(el("tableRows").querySelectorAll("[data-row]").length===4,"preview mutated table");
    }
    await open();
    edit();
    const main=host().firstElementChild;
    text(main,"三体");
    select(el("avFilterMode"),"or");
    el("avFilterAddGroup").click();
    let group=host().lastElementChild;
    const first=group;
    for(const [i,value] of ["分组新增独立行","分组","新增"].entries()){
        if(i){
            group.querySelector(".av-filter-add-group").click();
            group=group.querySelector(".av-filter-branch");
        }
        text(group.querySelector(".av-filter-rule"),value);
    }
    check(group.querySelector(".av-filter-add-group").disabled,"depth limit");
    first.querySelector(".av-filter-up").click();
    check(first===host().firstElementChild,"group order");
    await preview(2);
    select(main.querySelector(".av-filter-move"),"g1");
    check(!el("avFilterResult").textContent,"invalidate count");
    await preview(0);
    select(main.querySelector(".av-filter-move"),"g");
    check(main.querySelector(".av-filter-value").value==="三体","retained input");
    await preview(2);
    el("avFilterApply").click();
    await wait("save nested filter",()=>ready(table)&&el("tableRows").querySelectorAll("[data-row]").length===2);
    select(el("tableView"),gallery);
    await wait("independent gallery",()=>ready(gallery)&&el("galleryCards").querySelectorAll("[data-row]").length===4);
    el("tableClose").click();
    await wait("reopen saved tree",()=>!el("database").open);
    await open();
    edit();
    check(host().querySelectorAll(".av-filter-branch").length===3 && el("avFilterMode").value==="or","saved group depth");
    check(host().firstElementChild.classList.contains("av-filter-branch"),"saved order");
    el("avFilterClear").click();
    el("avFilterApply").click();
    await wait("restore unfiltered Books",()=>ready(table)&&el("tableRows").querySelectorAll("[data-row]").length===4);
    el("tableClose").click();
    await wait("close nested test",()=>!el("database").open);
};
