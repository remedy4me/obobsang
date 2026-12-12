// Invoked by the relation smoke test on the disposable Chinese guide notebook.
// The two existing author relations and their source metadata remain intact.
window.runFieldSmoke = async (el,input,wait,{open,authors,first,second,writer}) => {
    const check = (ok,label) => {
        if (!ok) throw Error("AV fields " + label + " / " + (el("avFieldsError")?.textContent || el("tableError").textContent));
    };
    const dialog = () => el("avFieldsDialog");
    const header = () => [...el("tableHeads").children].map(th=>th.textContent);
    const select = (key,value) => {
        const node = el("avFields" + key);
        node.value = value;
        check(node.value === value,"missing option " + value);
        node.dispatchEvent(new Event("change"));
    };
    const edit = () => {
        el("tableFieldsOpen").click();
        check(dialog()?.open,"open");
    };
    const create = (label,kind) => {
        edit();
        el("avFieldsNew").click();
        input("avFieldsName",label);
        select("Kind",kind);
    };
    async function submit() {
        const save = el("avFieldsSave");
        check(!save.disabled,"save enabled");
        save.click();
        await wait("save AV field",()=> !dialog() || el("avFieldsError").textContent);
        check(!dialog() && !el("database").inert && !el("tableError").textContent,"save");
    }
    const find = label => [...el("avFieldsRows").children].find(r=>r.querySelector('input[type=text]').value===label);
    const item = id => el("tableRows").querySelector('[data-row="' + id + '"]');
    const toggle = label => find(label).querySelector("input[type=checkbox]").click();
    input("tableNewTitle","草稿");
    el("tableFieldsOpen").click();
    check(!dialog() && el("tableError").textContent.includes("请先保存"),"draft guard");
    input("tableNewTitle","");
    create("联测备注","text");
    await submit();
    create("联测核准","checkbox");
    await submit();
    check(header().slice(-2).join() === "联测备注,联测核准","create");
    edit();
    const label = find("联测备注").querySelector("input[type=text]");
    label.value = "联测说明";
    label.dispatchEvent(new Event("input"));
    find("联测核准").querySelector(".av-field-up").click();
    toggle("联测说明");
    await submit();
    check(!header().includes("联测说明") && header().at(-1) === "联测核准","move and hide");
    edit();
    toggle("联测说明");
    await submit();
    check(header().slice(-2).join() === "联测核准,联测说明","redisplay");
    const note = item(first).querySelector('input[aria-label="联测说明"]');
    note.value = "首个单元格";
    note.dispatchEvent(new Event("input"));
    item(first).querySelector('input[aria-label="联测核准"]').click();
    el("tableSave").click();
    await wait("field cells saved",()=> !el("database").open);
    await open(authors);
    check(item(first).querySelector('input[aria-label="联测说明"]').value === "首个单元格","first value");
    check(item(first).querySelector('input[aria-label="联测核准"]').checked,"checkbox");

    // The guide is a notebook import. Never create a global relation index
    // from a notebook alone, but keep its existing relations usable.
    create("关联验证","relation");
    await wait("field target scope",()=> !el("avFieldsHint").textContent.includes("正在读取"));
    check(el("avFieldsSave").disabled && !el("avFieldsTarget").options.length,"single notebook scope");
    input("avFieldsName","联测作品计数");
    select("Kind","rollup");
    await wait("field targets",()=>el("avFieldsColumn").options.length>0);
    select("Column","20240208155918-gex3vhc");
    select("Operator","Count all");
    await submit();
    const index = header().indexOf("联测作品计数");
    check(index >= 0 && [first,second,writer].map(id=>item(id).cells[index].textContent).join() === "2,1,0","new rollup");
};
