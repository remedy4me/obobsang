// Runs against the detached author database created by runVisualSmoke.
window.runFormulaSmoke = async (el,input,wait) => {
    const resource = () => [...el("versions").querySelectorAll("button")].find(b=>b.textContent.includes("20240208155809-en6nazm"));
    const ready = () => el("database").open && !el("database").inert;
    const check = (ok,msg) => {
        if (!ok) throw Error("AV formula "+msg+" "+(el("avFormulaError")?.textContent || el("tableError").textContent));
    };
    const change = (id,value) => {
        el(id).value=value;
        check(el(id).value===value,"select "+id);
        el(id).dispatchEvent(new Event("change"));
    };
    const field = "20240208155809-jyz5j1a";
    const author = name=>[...el("tableRows").querySelectorAll("input")].find(n=>n.value===name);
    const open = async () => {
        resource().click();
        await wait("formula table",ready);
    };
    const close = async () => {
        el("tableClose").click();
        await wait("close formula table",()=>!el("database").open && !el("editor").inert);
    };
    async function save() {
        check(!el("avFormulaSave").disabled,"button");
        el("avFormulaSave").click();
        await wait("commit formula",()=>!el("avFormulaDialog") || el("avFormulaError").textContent);
        check(!el("avFormulaDialog") && ready() && !el("tableError").textContent,"commit");
    }
    el("resources").click();
    await wait("formula resources",()=>el("dialog").open && resource());
    await open();
    const original = el("tableView").value;
    el("tableFormulaOpen").click();
    input("avFormulaName","联测公式");
    input("avFormulaSource",'.action{querySQL "select 1"}');
    el("avFormulaPreview").click();
    await wait("reject forbidden action",()=>el("avFormulaError").textContent);
    input("avFormulaSource","待核 · ");
    change("avFormulaReference",field);
    el("avFormulaInsert").click();
    check(el("avFormulaSource").value==="待核 · .action{index .id_mod "+JSON.stringify(field)+"}","stable reference");
    el("avFormulaPreview").click();
    await wait("formula sample",()=>el("avFormulaResults").querySelector("output"));
    check(!el("tableHeads").textContent.includes("联测公式"),"read-only preview");
    await save();
    check(el("tableHeads").textContent.includes("联测公式"),"new column");
    const cell = author("联测任务");
    check(cell?.closest("tr").textContent.includes("待核 · 联测任务"),"source text");
    cell.value="联测任务二";
    cell.dispatchEvent(new Event("input"));
    el("tableSave").click();
    await wait("formula recomputed",()=>ready() && author("联测任务二")?.closest("tr").textContent.includes("待核 · 联测任务二"));
    el("tableFormulaOpen").click();
    const formula = [...el("avFormulaField").options].find(o=>o.textContent.includes("联测公式"));
    change("avFormulaField",formula.value);
    input("avFormulaSource",".action{.联测公式}");
    el("avFormulaSave").click();
    await wait("cycle rejected",()=>el("avFormulaError").textContent.includes("循环"));
    input("avFormulaSource","已核 · .action{index .id_mod "+JSON.stringify(field)+"}");
    await save();
    const board=[...el("tableView").options].find(o=>o.textContent.includes("项目看板")).value;
    change("tableView",board);
    await wait("board shows formula",()=>ready() && el("galleryCards").textContent.includes("已核 · 联测任务二"));
    change("tableView",original);
    await wait("formula original table",()=>ready() && !el("tableScroll").hidden);
    el("tableFormulaOpen").click();
    change("avFormulaField",field);
    input("avFormulaSource","作者 · .action{index .id_mod "+JSON.stringify(field)+"}");
    await save();
    await close();
    await open();
    const row=author("联测任务二")?.closest("tr");
    check(row?.querySelector(".av-rendered")?.textContent==="作者 · 联测任务二" &&
        row.textContent.includes("已核 · 联测任务二"),"display vs stored data");
    await close();
    el("cancel").click();
    await wait("close formula resources",()=>!el("dialog").open && !el("editor").inert);
};
