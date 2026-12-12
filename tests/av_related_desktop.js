// The isolated guide authors have 2 / 1 / 0 books after relation smoke.
window.runRelatedFilterSmoke=async(el,wait,{open,authors,first,three,writer})=>{
    const count="20240208161647-9kouyoq";
    const rows=()=>[...el("tableRows").querySelectorAll("[data-row]")].map(r=>r.dataset.row);
    const check=(ok,label)=>{
        if(!ok)throw Error("linked filters "+label+" / "+(el("avFilterError")?.textContent||el("tableError").textContent));
    };
    function select(node,value){
        node.value=value;
        check(node.value===value,"missing "+value);
        node.dispatchEvent(new Event("change",{bubbles:true}));
    }
    function edit(){
        el("tableFilterOpen").click();
        check(el("avFilterDialog")?.open&&el("avFilterRules"),"editor unavailable");
        return el("avFilterRules").firstElementChild;
    }
    async function preview(n){
        el("avFilterPreview").click();
        await wait("linked preview",()=>el("avFilterResult").textContent||el("avFilterError").textContent);
        check(el("avFilterResult").textContent.includes(n+" / 3"),"preview "+n);
    }
    async function save(n){
        el("avFilterApply").click();
        await wait("save linked filters",()=>el("avFilterError")?.textContent||(!el("avFilterDialog")?.open&&!el("database").inert));
        check(!el("avFilterDialog")?.open&&rows().length===n,"result "+n);
    }
    const row=edit();
    select(row.querySelector(".av-filter-field"),authors.field);
    const choice=row.querySelector('.av-filter-options input[value="'+three+'"]') ||
        [...row.querySelectorAll(".av-filter-options input")].find(item=>item.value===three);
    check(choice,"missing target");
    choice.click();
    await preview(1);
    check(rows().length===3,"preview wrote data");
    el("avFilterAdd").click();
    const next=el("avFilterRules").lastElementChild;
    select(next.querySelector(".av-filter-field"),count);
    select(next.querySelector(".av-filter-quantifier"),"All");
    select(next.querySelector(".av-filter-op"),"=");
    const number=next.querySelector(".av-filter-value");
    number.value="0";
    number.dispatchEvent(new Event("input",{bubbles:true}));
    select(el("avFilterMode"),"or");
    await preview(2);
    await save(2);
    check(rows().includes(first)&&rows().includes(writer),"exact ID or zero");
    await open(authors);
    check(rows().length===2,"independent reopen");
    check(edit().querySelector(".av-filter-options input:checked")?.value===three,"exact selection");
    check(el("avFilterRules").lastElementChild.querySelector(".av-filter-quantifier").value==="All","saved quantifier");
    el("avFilterClear").click();
    await save(3);
};
