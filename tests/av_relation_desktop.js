// Use the detached book and author created earlier in the isolated guide copy.
// Keep the guide's three original pairs intact, including their display order.
window.runRelationSmoke = async (el,input,wait) => {
    const books = {file:"20240208155918-uylgwbj", view:"20240208155918-7wjzu7p",
        field:"20240208160313-c1j9gn3", target:"作者"};
    const authors = {file:"20240208155809-en6nazm", view:"20240208155809-s7q4t80",
        field:"20240208160305-zpea2hv", target:"书籍"};
    const first = "20240208155900-dsz2mbr", second = "20240208160902-bv0t5ug";
    const earth = "20240208161625-9lg8l80", three = "20240208155931-cr0e00b", sea = "20240208160855-iv1fsnu";
    const check = (ok,label) => {
        if (!ok) throw Error("AV relation " + label + " / " + el("tableError").textContent +
            " / " + (el("avRelationError")?.textContent || ""));
    };
    const resource = table => [...el("versions").querySelectorAll("button")]
        .find(button => button.textContent.includes(table.file));
    const ready = () => el("database").open && !el("database").inert && !el("avRelationDialog")?.open;
    const editing = () => el("avRelationDialog")?.open && el("avRelationDialog").getAttribute("aria-busy") === "false";
    const row = id => el("tableRows").querySelector('[data-row="' + id + '"]');
    let current;
    const relation = id => row(id)?.querySelector('.av-relation[data-field="' + current.field + '"]');
    async function switchView(view) {
        if (el("tableView").value === view) return;
        el("tableView").value = view;
        el("tableView").dispatchEvent(new Event("change"));
        await wait("select relation view " + view, () => ready() && el("tableView").value === view);
    }
    async function close(restore = false) {
        if (restore) await switchView(current.original);
        el("tableClose").click();
        await wait("close relation table", () => !el("database").open && !el("editor").inert);
    }
    async function open(table, restore = false) {
        if (el("database").open) await close(restore);
        current = table;
        resource(table).click();
        await wait("load relation table " + table.file,ready);
        table.original ??= el("tableView").value;
        await switchView(table.view);
    }
    const candidates = () => [...el("avRelationCandidates").querySelectorAll(".av-relation-add[data-id]")];
    const selected = () => [...el("avRelationSelected").querySelectorAll(".av-relation-selected[data-id]")];
    function expect(ids) {
        const actual = selected().map(node => node.dataset.id);
        check(actual.join() === ids.join(),"expected [" + ids + "], got [" + actual + "]");
    }
    async function edit(id,ids) {
        check(relation(id),"missing editor " + id);
        relation(id).click();
        await wait("edit relation " + id,editing);
        check(!el("avRelationError").textContent,"load " + id);
        const notice = el("avRelationNotice").textContent;
        check(notice.includes("双向") && notice.includes(current.target),"target " + notice);
        expect(ids);
    }
    async function finish(save = false) {
        const button = el(save ? "avRelationSave" : "avRelationCancel");
        check(!button.disabled,"disabled " + button.id);
        button.click();
        await wait("close " + button.id,ready);
        check(!el("tableError").textContent,"reload failed");
    }
    function add(id) {
        const button = candidates().find(node => node.dataset.id === id);
        check(button && !button.disabled,"unavailable candidate " + id);
        button.click();
        check(candidates().find(node => node.dataset.id === id)?.disabled,"allowing duplicate " + id);
    }
    function counts(a,b,c) {
        const index = [...el("tableHeads").children].findIndex(node => node.textContent === "作品数");
        check(index >= 0,"missing Count all");
        const actual = [first,second,writer].map(id => row(id)?.cells[index]?.textContent);
        check(actual.join() === [a,b,c].join(),"Count all " + actual);
    }

    el("resources").click();
    await wait("relation fixtures", () => el("dialog").open && resource(books) && resource(authors));
    await open(books);
    const title = [...el("tableRows").querySelectorAll('input[aria-label="书名"]')]
        .find(node => node.value === "分组新增独立行");
    check(title,"missing detached book");
    const book = title.closest("[data-row]").dataset.row;
    const original = title.value;
    title.value += "（草稿）";
    title.dispatchEvent(new Event("input"));
    check(relation(book),"missing book relation");
    relation(book).click();
    check(ready() && el("tableError").textContent.includes("请先保存") &&
        !el("tableSave").disabled && title.value === original + "（草稿）","lost cell draft");
    title.value = original;
    title.dispatchEvent(new Event("input"));
    check(el("tableSave").disabled,"draft not reset");

    await edit(book,[]);
    input("avRelationSearch","新增作家");
    await wait("search detached author", () => editing() && candidates().length === 1 &&
        candidates()[0].textContent.includes("新增作家"));
    const writer = candidates()[0].dataset.id;
    add(writer);
    expect([writer]);
    await finish();
    await edit(book,[]);
    input("avRelationSearch","桌面端验证");
    await wait("find renamed author", () => editing() && candidates().length === 1 && candidates()[0].dataset.id === first);
    add(first);
    input("avRelationSearch","");
    await wait("clear author search", () => editing() && candidates().length === 3);
    expect([first]);
    add(writer);
    add(second);
    expect([first,writer,second]);
    selected()[1].querySelector(".av-relation-up").click();
    expect([writer,first,second]);
    selected()[1].querySelector(".av-relation-down").click();
    expect([writer,second,first]);
    selected()[1].querySelector(".av-relation-remove").click();
    expect([writer,first]);
    await finish(true);
    await open(books);
    check(relation(book)?.textContent === "新增作家、桌面端验证","saved author labels");
    await edit(book,[writer,first]);
    await finish();

    // Remove one association from its reverse side and verify both rollups
    // and the reloaded book before clearing the remaining association.
    await open(authors);
    counts(3,1,1);
    check(relation(writer)?.textContent === original,"reverse book label");
    await edit(first,[earth,three,book]);
    await finish();
    await edit(writer,[book]);
    selected()[0].querySelector(".av-relation-remove").click();
    expect([]);
    await finish(true);
    counts(3,1,0);
    await open(books);
    await edit(book,[first]);
    el("avRelationClear").click();
    expect([]);
    await finish(true);
    await open(books);
    for (const [id,ids] of [[book,[]],[earth,[first]],[three,[first]],[sea,[second]]]) {
        await edit(id,ids);
        await finish();
    }
    await open(authors,true);
    counts(2,1,0);
    for (const [id,ids] of [[first,[earth,three]],[second,[sea]],[writer,[]]]) {
        await edit(id,ids);
        await finish();
    }
    // Switch the guide's existing rollup to original values, reopen
    // to verify persistence, then restore the original operator.
    const rollup = () => el("avRollupDialog");
    const changeRollup = async (previous,next) => {
        check(!el("tableRollupOpen").hidden,"missing rollup editor");
        el("tableRollupOpen").click();
        await wait("open rollup editor", () => rollup()?.open);
        const operator = el("avRollupOperator");
        check(operator.value === previous && el("avRollupSave").disabled,"incorrect current operator");
        check(el("avRollupTarget").textContent.includes("书名"),"incorrect rollup target");
        operator.value = next;
        operator.dispatchEvent(new Event("change"));
        check(!el("avRollupSave").disabled,"operator selection");
        el("avRollupSave").click();
        await wait("save rollup operator", () => ready() && !rollup());
        check(!el("tableError").textContent,"rollup save");
    };
    input("tableViewName","未保存");
    el("tableRollupOpen").click();
    check(!rollup() && el("tableError").textContent.includes("请先保存"),"rollup draft guard");
    input("tableViewName","");
    const titles = relation(first).textContent.split("、").join(", ");
    const single = relation(second).textContent;
    await changeRollup("Count all","");
    counts(titles,single,"");
    await open(authors);
    counts(titles,single,"");
    await changeRollup("","Count all");
    counts(2,1,0);
    await window.runRelatedFilterSmoke(el,wait,{open,authors,first,three,writer});
    await window.runFieldSmoke(el,input,wait,{open,authors,first,second,writer});
    await close(true);
    el("cancel").click();
    await wait("close relation resources", () => !el("dialog").open && !el("editor").inert);
};
