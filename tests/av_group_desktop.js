// The smoke profile contains an imported copy of the guide's books database.
// Its table and gallery share the same three rows and one multi-select field.
window.runGroupSmoke = async (el, input, wait) => {
    const table = "20240208155918-7wjzu7p", gallery = "20250615173530-5yn6s87";
    const field = "20240208160021-bpcl3hm";
    const first = "20240208160855-iv1fsnu", novel = "20240208155931-cr0e00b";
    const block = () => el("reader").querySelector('button[data-block="20240208155914-zazoj5v"]');
    const ready = view => el("database").open && !el("database").inert && el("tableView").value === view;
    const host = () => el(el("tableView").value === gallery ? "galleryCards" : "tableRows");
    const rows = () => [...host().querySelectorAll("[data-row]")];
    const order = () => rows().map(r => r.dataset.row).join(",");
    const group = () => [...host().querySelectorAll(".av-group[data-group]")]
        .find(g => g.textContent.includes("科幻"));
    const fold = () => group()?.querySelector("button.av-group-fold");
    const expanded = () => fold()?.getAttribute("aria-expanded");
    const members = g => g ? rows().filter(r => r.dataset.group === g.dataset.group) : [];
    const choice = () => rows().find(r => r.dataset.row === first)?.querySelector(".av-choice[data-kind=mSelect]");
    const flat = () => el("tableGroupFlat").getAttribute("aria-pressed") === "true";
    const check = (ok, message) => {
        if (!ok) throw Error("group " + message + " / " + el("tableError").textContent +
            " / " + (el("tableGroupNotice")?.textContent || ""));
    };
    const select = (id,value) => {
        el(id).value = value;
        check(el(id).value === value, "missing option " + value);
        el(id).dispatchEvent(new Event("change",{bubbles:true}));
    };
    const open = async () => {
        await wait("ready to reopen grouped database", () => !el("database").open && !el("editor").inert && block());
        block().click();
        await wait("open books table", () => ready(table));
    };
    const close = async () => {
        el("tableClose").click();
        await wait("close books database", () => !el("database").open);
    };
    async function apply(view) {
        select("tableGroupField",field);
        check(!el("tableGroupApply").disabled, "cannot group by type");
        el("tableGroupApply").click();
        await wait("group by type " + view, () => ready(view) && expanded() === "true" &&
            members(group()).length === 3);
        check(!host().querySelector(".av-choice, td input") && el("tableGroupFlat").hidden === (view === gallery),
            "grouped cells should be read-only");
        input("tableFilter","三体");
        await wait("filter within group " + view, () => rows().length === 1 &&
            members(group())[0]?.dataset.row === novel);
        input("tableFilter","");
        await wait("restore all group members", () => members(group()).length === 3);
    }
    async function ungroup(view, original) {
        el("tableUngroup").click();
        await wait("restore ungrouped order " + view, () => ready(view) &&
            !host().querySelector(".av-group") && order() === original);
    }
    async function editType(clear) {
        el("tableGroupFlat").click();
        await wait("flat grouped table", () => ready(table) && flat() && !group() && choice() && rows().length === 3);
        check(choice().classList.contains("empty") === !clear, "unexpected initial type");
        choice().click();
        await wait("edit type in flat mode", () => el("avChoiceDialog")?.open);
        if (clear) el("avChoiceClear").click();
        else el("avChoiceOptions").querySelector("input").click();
        el("avChoiceApply").click();
        const draft = () => choice()?.classList.contains("modified") && !el("tableSave").disabled;
        await wait("flat mode draft", () => !el("avChoiceDialog") && draft());
        el("tableGroupFlat").click();
        await wait("guard unsaved draft", () => ready(table) && flat() && draft() &&
            el("tableError").textContent.includes("保存"));
        el("tableSave").click();
        await wait("regroup after saving type", () => ready(table) && !flat() &&
            members(group()).length === (clear ? 2 : 3));
        if (clear) {
            const empty = host().querySelector('.av-group[data-empty="true"]');
            check(members(empty).length === 1 && members(empty)[0].dataset.row === first,
                "cleared row did not move to unassigned group");
        }
    }

    await open();
    check(!group() && rows().length === 3 && choice()?.textContent === "科幻", "unexpected guide fixture");
    const original = order();
    await apply(table);
    fold().click();
    await wait("collapse science fiction", () => ready(table) && expanded() === "false" && !rows().length);
    await close();
    await open();
    check(expanded() === "false" && !rows().length, "fold state lost after reopening");
    fold().click();
    await wait("expand science fiction", () => ready(table) && expanded() === "true" && rows().length === 3);
    await editType(true);
    await editType(false);

    // Changing the gallery must leave the table's grouping intact.
    select("tableView",gallery);
    await wait("independent gallery", () => ready(gallery) && !group() && rows().length === 3);
    const cards = order();
    await apply(gallery);
    check(members(group()).every(card => card.classList.contains("gallery-card")), "grouped card layout");
    await ungroup(gallery,cards);
    select("tableView",table);
    await wait("table still grouped", () => ready(table) && members(group()).length === 3);
    await ungroup(table,original);
    await close();
    await open();
    check(!group() && order() === original && rows().every(r => r.querySelector(".av-choice")?.textContent === "科幻"),
        "table order or choices changed");
    select("tableView",gallery);
    await wait("gallery ungroup persisted", () => ready(gallery) && !group() && order() === cards);

    // Both guide views have no filters or date defaults. Group both before
    // inserting to exercise the inactive gallery's saved membership as well.
    await apply(gallery);
    select("tableView",table);
    await wait("return to ungrouped books", () => ready(table) && order() === original);
    await apply(table);
    check(el("tableAddForm").hidden, "add form visible in read-only grouped table");
    el("tableGroupFlat").click();
    await wait("add row in flat mode", () => ready(table) && flat() && !el("tableAddForm").hidden);
    const title = "分组新增独立行";
    input("tableNewTitle",title);
    el("tableAddRow").click();
    const added = () => rows().find(r => r.querySelector('input[aria-label="书名"]')?.value === title);
    await wait("stay flat after grouped insertion", () => ready(table) && flat() &&
        !el("tableNewTitle").value && rows().length === 4 && added());
    const id = added().dataset.row;
    check(/^\d{14}-[a-z0-9]{7}$/.test(id) && order() === original + "," + id &&
        added().querySelector(".av-choice.empty"), "unexpected detached row identity, default or order");
    const hasNewRow = () => {
        const empty = members(host().querySelector('.av-group[data-empty="true"]'));
        return rows().length === 4 && members(group()).length === 3 && empty.length === 1 &&
            empty[0].dataset.row === id && empty[0].textContent.includes(title);
    };
    el("tableGroupFlat").click();
    await wait("new row in unassigned group", () => ready(table) && !flat() && hasNewRow());
    await close();
    await open();
    check(hasNewRow(), "new row missing after reopening grouped table");
    select("tableView",gallery);
    await wait("new unassigned card in grouped gallery", () => ready(gallery) && hasNewRow());
    await ungroup(gallery,cards + "," + id);
    select("tableView",table);
    await wait("table still contains new row", () => ready(table) && hasNewRow());
    await ungroup(table,original + "," + id);
    await close();
};
