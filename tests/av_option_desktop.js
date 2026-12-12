// Use the temporary guide copy's populated Books mSelect and the separate
// empty single-select database. Remove only the options created here.
window.runOptionSmoke = async (el, input, wait) => {
    const table = "20240208155918-7wjzu7p", multi = "20240208160021-bpcl3hm";
    const singleTable = "20251230141609-lcme2fh", single = "20251230141609-sel0001";
    const books = ["20240208160855-iv1fsnu", "20240208155931-cr0e00b"];
    const added = "桌测入选", renamed = "桌测获奖", status = "待复核";
    const block = () => el("reader").querySelector('button[data-block="20240208155914-zazoj5v"]');
    const ready = () => el("database").open && !el("database").inert && !el("avOptionsDialog")?.open;
    const check = (ok,label) => {
        if (!ok) throw Error("AV options " + label + " / " + el("tableError").textContent +
            " / " + (el("avOptionError")?.textContent || ""));
    };
    const select = (id,value) => {
        el(id).value = value;
        check(el(id).value === value,"missing " + id + " value " + value);
        el(id).dispatchEvent(new Event("change",{bubbles:true}));
    };
    async function openBooks() {
        await wait("ready for option smoke", () => !el("database").open && !el("editor").inert && block());
        block().click();
        await wait("books for option management", () => ready() && el("tableView").value === table);
    }
    async function closeTable() {
        el("tableClose").click();
        await wait("close option smoke table", () => !el("database").open);
    }
    const items = () => [...el("avOptionsList").querySelectorAll(".av-option-item[data-name]")];
    const item = name => items().find(node => node.dataset.name === name);
    async function manage(field) {
        el("tableOptionsOpen").click();
        await wait("manage options " + field, () => el("avOptionsDialog")?.open && el("avOptionsField")?.options.length);
        if (el("avOptionsField").value !== field) select("avOptionsField",field);
    }
    async function dismiss() {
        el("avOptionsClose").click();
        await wait("close option manager",ready);
    }
    async function edit(name) {
        check(item(name),"missing option " + name);
        item(name).click();
        await wait("inspect " + name, () => el("avOptionName").value === name);
    }
    async function save(name,color,desc) {
        input("avOptionName",name);
        select("avOptionColor",color);
        input("avOptionDesc",desc);
        el("avOptionSave").click();
        await wait("persist option " + name,ready);
    }
    async function inspect(name,color,desc) {
        await edit(name);
        check(el("avOptionColor").value === color && el("avOptionDesc").value === desc,
            "lost color or description for " + name);
    }
    async function remove(name,uses,cancel = false) {
        await edit(name);
        el("avOptionDelete").click();
        await wait("preview option deletion", () => !el("avOptionImpact").hidden && !el("avOptionConfirm").disabled);
        const impact = el("avOptionImpact").textContent;
        check(impact.includes(name) && impact.includes(uses + " 行"),"wrong impact " + impact);
        if (cancel) {
            el("avOptionBack").click();
            await wait("back from delete confirmation", () => el("avOptionImpact").hidden && item(name));
            await dismiss();
        } else {
            el("avOptionConfirm").click();
            await wait("confirm option deletion " + name,ready);
        }
    }

    const cell = id => el("tableRows").querySelector('[data-row="' + id + '"] .av-choice[data-kind=mSelect]');
    const labels = () => [...el("tableRows").querySelectorAll(".av-choice[data-kind=mSelect]")]
        .map(button => [button.closest("[data-row]").dataset.row, button.textContent]);
    await openBooks();
    const original = JSON.stringify(labels());
    check(books.every(id => cell(id)?.textContent === "科幻"),"initial selections");
    await manage(multi);
    check(item("科幻") && !item(added) && !item(renamed),"initial multi-select options");
    el("avOptionAdd").click();
    await save(added,"4","新增说明");
    await manage(multi);
    await inspect(added,"4","新增说明");
    input("avOptionDesc","尚未保存的选项说明");
    check(el("avOptionUp").disabled && el("avOptionDown").disabled,"reordering allowed with an option draft");
    item("科幻").click();
    check(el("avOptionError").textContent && el("avOptionName").value === added &&
        el("avOptionDesc").value === "尚未保存的选项说明","switch discarded option draft");
    el("avOptionReset").click();
    check(el("avOptionDesc").value === "新增说明","reset did not restore description");
    await dismiss();
    for (const id of books) {
        cell(id).click();
        await wait("choose new option", () => el("avChoiceDialog")?.open);
        const checkbox = name => el("avChoiceOptions").querySelector('input[type="checkbox"][value="' + name + '"]');
        check(checkbox("科幻")?.checked && checkbox(added) && !checkbox(added).checked,"unexpected picker state");
        checkbox(added).click();
        el("avChoiceApply").click();
        await wait("draft with both options", () => cell(id)?.classList.contains("modified") &&
            cell(id).textContent.includes(added) && !el("tableSave").disabled);
    }
    el("tableOptionsOpen").click();
    await wait("protect choice drafts", () => ready() && el("tableError").textContent.includes("请先保存"));
    check(books.every(id => cell(id).classList.contains("modified")),"draft discarded");
    el("tableSave").click();
    await wait("save two rows", () => !el("database").open);
    await openBooks();
    check(books.every(id => cell(id).textContent.includes(added)),"selection did not persist");
    await manage(multi);
    await edit(added);
    input("avOptionName","科幻");
    el("avOptionSave").click();
    await wait("reject duplicate option", () => el("avOptionsDialog")?.open &&
        el("avOptionError").textContent.includes("同名") && item(added) && item("科幻"));
    await save(renamed,"8","更新后的说明 🌱");
    const migrated = () => books.every(id => cell(id).textContent.includes(renamed) &&
        cell(id).textContent.includes("科幻") && !cell(id).textContent.includes(added));
    check(migrated(),"rename did not refresh both rows");
    await closeTable();
    await openBooks();
    check(migrated(),"renamed values lost on reopen");
    await manage(multi);
    check(!item(added),"old option still exists");
    await inspect(renamed,"8","更新后的说明 🌱");

    const order = () => items().map(node => node.dataset.name).join(",");
    const initial = order();
    check(initial === "科幻," + renamed && !el("avOptionUp").disabled && el("avOptionDown").disabled,
        "incorrect order or last-option boundary");
    input("avOptionSearch",renamed);
    check(items().length === 1 && item(renamed) && el("avOptionUp").disabled && el("avOptionDown").disabled,
        "reordering allowed during temporary search");
    input("avOptionSearch","");
    await edit(renamed);
    async function move(button,expected) {
        check(!el(button).disabled,"disabled " + button);
        el(button).click();
        await wait("auto-save option move " + button,ready);
        await closeTable();
        await openBooks();
        check(migrated(),"option move changed selected values");
        cell(books[0]).click();
        await wait("check reordered choice picker", () => el("avChoiceDialog")?.open);
        const picks = [...el("avChoiceOptions").querySelectorAll("input")];
        check(picks.map(p => p.value).join(",") === expected && picks.every(p => p.checked),
            "picker lost option order or checked values");
        el("avChoiceCancel").click();
        await manage(multi);
        check(order() === expected,"option order lost on reopen");
        await inspect(renamed,"8","更新后的说明 🌱");
    }
    await move("avOptionUp",renamed + ",科幻");
    check(el("avOptionUp").disabled && !el("avOptionDown").disabled,"incorrect first-option boundary");
    await move("avOptionDown",initial);
    check(!el("avOptionUp").disabled && el("avOptionDown").disabled,"last-option boundary not restored");
    await remove(renamed,2,true);
    check(migrated(),"cancel removed selected values");
    await manage(multi);
    await remove(renamed,2);
    await closeTable();
    await openBooks();
    check(JSON.stringify(labels()) === original,"deletion changed unrelated selections or row order");
    await manage(multi);
    check(!item(added) && !item(renamed),"deleted option reappeared");
    await inspect("科幻","1","");
    await dismiss();
    await closeTable();

    // Spec 5 in the guide omits options and values entirely. Creating the
    // first option must not require seeding a row or saving a cell first.
    const resource = () => [...el("versions").querySelectorAll("button")]
        .find(button => button.textContent.includes("20251230141609-2kvghrg"));
    async function openSingle() {
        resource().click();
        await wait("open guide single-select", () => ready() && el("tableView").value === singleTable);
        await manage(single);
    }
    el("resources").click();
    await wait("single-select fixture", () => el("dialog").open && resource());
    await openSingle();
    check(!items().length,"expected empty single-select");
    el("avOptionAdd").click();
    await save(status,"6","单选说明");
    await closeTable();
    await openSingle();
    await inspect(status,"6","单选说明");
    await remove(status,0);
    await closeTable();
    await openSingle();
    check(!items().length && !el("tableRows").querySelector("[data-row]"),"single-select not restored");
    await dismiss();
    await closeTable();
    el("cancel").click();
    await wait("close guide resources", () => !el("dialog").open && !el("editor").inert);
};
