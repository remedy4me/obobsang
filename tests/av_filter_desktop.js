// Run after runGroupSmoke in the disposable guide copy. The books database
// now has three 科幻 rows and one unassigned row, in two ungrouped views.
window.runFilterSmoke = async (el, input, wait) => {
    const table = "20240208155918-7wjzu7p", gallery = "20250615173530-5yn6s87";
    const title = "20240208155918-gex3vhc", type = "20240208160021-bpcl3hm";
    const first = "20240208160855-iv1fsnu", novel = "20240208155931-cr0e00b";
    const block = () => el("reader").querySelector('button[data-block="20240208155914-zazoj5v"]');
    const host = () => el(el("tableView").value === gallery ? "galleryCards" : "tableRows");
    const rows = () => [...host().querySelectorAll("[data-row]")];
    const ids = () => rows().map(row => row.dataset.row);
    const choice = () => rows().find(row => row.dataset.row === first)?.querySelector(".av-choice[data-kind=mSelect]");
    const ready = view => el("database").open && !el("database").inert &&
        el("tableView").value === view && !el("avFilterDialog")?.open;
    const counted = (n,total) => rows().length === n && el("tableCount").textContent.includes(n + " / " + total);
    const filtered = (view,n) => ready(view) && counted(n,n) &&
        !el("tableFilterNotice").hidden && el("tableFilterNotice").textContent.includes(n + " / 4");
    const check = (condition,label) => {
        if (!condition) throw Error("view filter " + label + " / " + [el("tableError"),
            el("tableCount"),el("tableFilterNotice"),el("avFilterError")].map(e => e?.textContent || "").join(" / "));
    };
    const select = (control,value) => {
        control.value = value;
        check(control.value === value,"missing option " + value);
        control.dispatchEvent(new Event("change",{bubbles:true}));
    };
    const open = async () => {
        await wait("ready to open filtered database", () => !el("database").open && !el("editor").inert && block());
        block().click();
        await wait("open default books table", () => ready(table));
    };
    const close = async () => {
        el("tableClose").click();
        await wait("close filtered books", () => !el("database").open);
    };
    const rule = () => el("avFilterRules").querySelector(".av-filter-rule");
    const field = () => rule()?.querySelector(".av-filter-field");
    const operator = () => rule()?.querySelector(".av-filter-op");
    const option = () => rule()?.querySelector('.av-filter-options input[type="checkbox"][value="科幻"]');
    const value = () => rule()?.querySelector(".av-filter-value");
    async function edit() {
        el("tableFilterOpen").click();
        await wait("open native filter editor", () => el("avFilterDialog")?.open && field());
    }
    async function clear(view,key) {
        await edit();
        check(field().value === key && operator().value === "Contains" &&
            (key === type ? option()?.checked : value()?.value === "三体"), "stored rule lost");
        el("avFilterClear").click();
        check(!rule() && rows().length < 4, "clear must only change the filter draft");
        el("avFilterApply").click();
        await wait("clear native condition " + key, () => ready(view) && counted(4,4));
    }
    async function changeType(remove) {
        choice().click();
        await wait("edit type for membership change", () => el("avChoiceDialog")?.open);
        if (remove) el("avChoiceClear").click();
        else el("avChoiceOptions").querySelector("input").click();
        el("avChoiceApply").click();
        await wait("keep edited row until saved", () => choice()?.classList.contains("modified") &&
            !el("tableSave").disabled);
        if (remove) {
            el("tableFilterOpen").click();
            await wait("protect unsaved cell from view filters", () => ready(table) &&
                el("tableError").textContent.includes("请先保存") && choice()?.classList.contains("modified"));
        }
        el("tableSave").click();
    }

    await open();
    check(counted(4,4) && choice()?.textContent === "科幻", "unexpected guide data");
    const original = ids();
    const unassigned = rows().find(row => row.querySelector(".av-choice.empty"))?.dataset.row;
    check(unassigned && ids().includes(novel), "missing unassigned row or 三体");
    // Reopen a unary rule and change just the operator. Its option picker
    // must be created even though the stored rule had no selected values.
    await edit();
    select(field(),type);
    select(operator(),"Is empty");
    el("avFilterApply").click();
    await wait("filter missing choices", () => filtered(table,1) && ids()[0] === unassigned);
    await edit();
    check(field().value === type && operator().value === "Is empty", "missing stored empty rule");
    select(operator(),"Contains");
    check(option(), "operator change did not restore the option picker");
    option().click();
    el("avFilterApply").click();
    await wait("filter by science fiction", () => filtered(table,3));
    check(!ids().includes(unassigned), "unassigned row passed a type filter");
    input("tableFilter","三体");
    await wait("keyword narrows filtered table", () => counted(1,3) && ids()[0] === novel);
    input("tableFilter","分组新增独立行");
    await wait("keyword cannot revive filtered-out rows", () => counted(0,3));
    input("tableFilter","");
    await wait("clearing keyword keeps native filter", () => filtered(table,3));
    await close();
    await open();
    check(filtered(table,3) && !ids().includes(unassigned), "table filter lost on reopen");

    // A second condition on the title must be intersected or unioned with
    // the saved choice rule. Cancelling a change must leave the result alone.
    await edit();
    el("avFilterAdd").click();
    const second = () => el("avFilterRules").querySelectorAll(".av-filter-rule")[1];
    select(second().querySelector(".av-filter-field"), title);
    select(second().querySelector(".av-filter-op"), "Contains");
    second().querySelector(".av-filter-value").value = "三体";
    el("avFilterApply").click();
    await wait("native intersection", () => filtered(table,1) && ids()[0] === novel);
    await edit();
    select(el("avFilterMode"), "or");
    second().querySelector(".av-filter-value").value = "分组新增独立行";
    el("avFilterApply").click();
    await wait("native union", () => filtered(table,4) && ids().includes(unassigned));
    await edit();
    check(el("avFilterMode").value === "or" && second(), "two-rule union not saved");
    el("avFilterClear").click();
    el("avFilterCancel").click();
    await wait("cancel clearing union", () => filtered(table,4));
    await edit();
    second().querySelector(".av-filter-delete").click();
    select(el("avFilterMode"), "and");
    el("avFilterApply").click();
    await wait("single condition after removing title", () => filtered(table,3) && !ids().includes(unassigned));

    select(el("tableGroupField"),type);
    el("tableGroupApply").click();
    const group = () => [...host().querySelectorAll(".av-group")].find(g => g.textContent.includes("科幻"));
    await wait("group only visible rows", () => filtered(table,3) && group() &&
        rows().every(row => row.dataset.group === group().dataset.group) && !ids().includes(unassigned));
    const emptyGroup = () => host().querySelector('.av-group[data-empty="true"]');
    check(emptyGroup() && !el("tableGroupHideEmpty").disabled, "native filter should allow hiding empty groups");
    el("tableGroupHideEmpty").click();
    await wait("hide filtered empty bucket", () => filtered(table,3) &&
        el("tableGroupHideEmpty").checked && !emptyGroup());
    el("tableUngroup").click();
    await wait("ungroup retains filtering", () => filtered(table,3) && !group() && choice());
    await changeType(true);
    await wait("saved type change removes row", () => filtered(table,2) &&
        !ids().includes(first) && !ids().includes(unassigned));

    select(el("tableView"),gallery);
    await wait("table rules do not filter gallery", () => ready(gallery) && counted(4,4));
    const originalCards = ids().join(",");
    await edit();
    select(field(),title);
    select(operator(),"Contains");
    value().value = "三体";
    value().dispatchEvent(new Event("input",{bubbles:true}));
    el("avFilterApply").click();
    await wait("apply gallery title filter", () => filtered(gallery,1));
    check(ids()[0] === novel && rows()[0].classList.contains("gallery-card"), "gallery match");
    await close();
    await open();
    check(filtered(table,2) && !choice(), "table and gallery filters mixed");
    await clear(table,type);
    check(choice()?.classList.contains("empty"), "type change not persisted");
    await changeType(false);
    await wait("close after restoring original type", () => !el("database").open);
    await open();
    check(counted(4,4) && choice()?.textContent === "科幻" && ids().join(",") === original.join(","),
        "table data or order not restored");
    select(el("tableView"),gallery);
    await wait("independent saved gallery filter", () => filtered(gallery,1) && ids()[0] === novel);
    await clear(gallery,title);
    check(ids().join(",") === originalCards, "gallery order changed");
    await close();
    await open();
    select(el("tableView"),gallery);
    await wait("gallery filter cleared on reopen", () => ready(gallery) && counted(4,4) && ids().join(",") === originalCards);
    await close();
};
