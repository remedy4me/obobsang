// The desktop runner augments only its temporary guide copy with this field.
window.runDateSmoke = async (el, input, wait) => {
    const table = "20240208155918-7wjzu7p", gallery = "20250615173530-5yn6s87";
    const column = "20261212000500-avdate1";
    const single = "20240208160855-iv1fsnu", ranged = "20240208155931-cr0e00b";
    const day = "2024-02-29", start = "2024-03-02T09:20", end = "2024-03-05T17:45";
    const rangeText = "2024-03-02 09:20 → 2024-03-05 17:45";
    const block = () => el("reader").querySelector('button[data-block="20240208155914-zazoj5v"]');
    const row = id => el("tableRows").querySelector('[data-row="' + id + '"]');
    const cell = id => row(id)?.querySelector("button.av-date");
    const ready = () => el("database").open && !el("database").inert && el("tableView").value === table &&
        !el("avDateDialog")?.open && !el("avFilterDialog")?.open;
    const check = (ok,label) => {
        if (!ok) throw Error("AV date " + label + " / " +
            ["avDateError","avFilterError","tableError","tableFilterNotice"].map(id => el(id)?.textContent || "").join(" / "));
    };
    const select = (control,value) => {
        control.value = value;
        check(control.value === value,"missing option " + value);
        control.dispatchEvent(new Event("change",{bubbles:true}));
    };
    const toggle = (id,enabled) => {
        if (el(id).checked !== enabled) el(id).click();
        check(el(id).checked === enabled,"cannot change " + id);
    };
    async function open() {
        await wait("date test database block", () => !el("database").open && !el("editor").inert && block());
        block().click();
        await wait("open date test table", ready);
    }
    async function save() {
        check(!el("tableSave").disabled,"missing date draft");
        el("tableSave").click();
        await wait("save date batch", () => !el("database").open);
    }
    async function edit(id) {
        check(cell(id) && !cell(id).disabled,"no date editor for " + id);
        cell(id).click();
        await wait("open date dialog", () => el("avDateDialog")?.open);
    }
    const empty = id => cell(id)?.classList.contains("empty");
    const changed = id => cell(id)?.classList.contains("modified");
    await open();
    if (!window.testDate && !el("tableHeads").textContent.includes("联测日期")) {
        el("tableClose").click();
        await wait("skip unmodified guide", () => !el("database").open);
        return;
    }
    check(el("tableHeads").textContent.includes("联测日期") && empty(single) && empty(ranged),
        "missing injected date column or empty cells");
    await edit(single);
    toggle("avDateOnly",true);
    input("avDateStart",day);
    el("avDateApply").click();
    await wait("date-only draft", () => ready() && changed(single) && cell(single).textContent === day);
    await edit(single);
    input("avDateStart","2024-03-01");
    el("avDateCancel").click();
    await wait("cancel keeps previous date draft", () => ready() && changed(single) && cell(single).textContent === day);

    await edit(ranged);
    toggle("avDateOnly",false);
    check(el("avDateStart").type === "datetime-local","time control");
    input("avDateStart",start);
    toggle("avDateRange",true);
    input("avDateEnd","2024-03-01T18:00");
    el("avDateApply").click();
    await wait("reject reversed date range", () => el("avDateDialog")?.open && el("avDateError").textContent);
    check(el("avDateStart").value === start && empty(ranged),"invalid range changed the cell");
    input("avDateEnd",end);
    el("avDateApply").click();
    await wait("two date drafts", () => ready() && changed(single) && changed(ranged) &&
        cell(ranged).textContent === rangeText);
    await save();
    await open();
    check(cell(single)?.textContent === day && cell(ranged)?.textContent === rangeText,"date text after save");
    await edit(single);
    check(el("avDateOnly").checked && !el("avDateRange").checked && el("avDateStart").value === day,
        "lost date-only flag");
    el("avDateCancel").click();
    await wait("close stored date",ready);
    await edit(ranged);
    check(!el("avDateOnly").checked && el("avDateRange").checked &&
        el("avDateStart").value === start && el("avDateEnd").value === end,"local times changed");
    el("avDateCancel").click();
    await wait("close stored interval",ready);

    select(el("tableView"),gallery);
    const card = id => el("galleryCards").querySelector('[data-row="' + id + '"] [data-column="' + column + '"] span');
    await wait("gallery formats both dates", () => !el("database").inert &&
        card(single)?.textContent === day && card(ranged)?.textContent === rangeText);
    select(el("tableView"),table);
    await wait("return to date table", () => ready() && cell(ranged));

    const rule = selector => el("avFilterRules").querySelector(".av-filter-rule " + selector);
    const setRuleValue = (selector,raw) => {
        const field = rule(selector);
        field.value = raw;
        field.dispatchEvent(new Event("input",{bubbles:true}));
        field.dispatchEvent(new Event("change",{bubbles:true}));
    };
    async function filters() {
        el("tableFilterOpen").click();
        await wait("date filter editor", () => el("avFilterDialog")?.open && rule(".av-filter-field"));
    }
    const count = n => ready() && el("tableRows").querySelectorAll("[data-row]").length === n;
    await filters();
    select(rule(".av-filter-field"),column);
    select(rule(".av-filter-op"),"Is between");
    select(rule(".av-filter-endpoint"),"start");
    setRuleValue(".av-filter-date-start",day);
    setRuleValue(".av-filter-date-end","2024-03-02");
    el("avFilterApply").click();
    await wait("inclusive start-date filter", () => count(2) && row(single) && row(ranged));
    await filters();
    check(rule(".av-filter-date-start").value === day && rule(".av-filter-date-end").value === "2024-03-02",
        "date filter boundaries not restored");
    select(rule(".av-filter-op"),"=");
    select(rule(".av-filter-endpoint"),"end");
    setRuleValue(".av-filter-date-start","2024-03-05");
    el("avFilterApply").click();
    await wait("filter by end date", () => count(1) && row(ranged));
    await filters();
    check(rule(".av-filter-endpoint").value === "end","lost end-date endpoint");
    // Current local time is not fixed in the smoke runner. Verify the
    // relative rule's persistence without expecting any particular rows.
    select(rule(".av-filter-date-mode"),"relative");
    const relative = ".av-filter-relative-start ";
    select(rule(relative + ".av-filter-direction"),"1");
    select(rule(relative + ".av-filter-unit"),"2");
    setRuleValue(relative + ".av-filter-count","3");
    el("avFilterApply").click();
    await wait("save relative date condition",ready);
    el("tableClose").click();
    await wait("close relative date filter", () => !el("database").open);
    await open();
    await filters();
    check(rule(".av-filter-field").value === column && rule(".av-filter-op").value === "=" &&
        rule(".av-filter-date-mode").value === "relative" && rule(".av-filter-endpoint").value === "end" &&
        rule(relative + ".av-filter-direction").value === "1" &&
        rule(relative + ".av-filter-unit").value === "2" && rule(relative + ".av-filter-count").value === "3",
        "relative rule was not restored");
    el("avFilterClear").click();
    el("avFilterApply").click();
    await wait("clear date filters", () => count(4) && row(single) && row(ranged));

    for (const id of [single,ranged]) {
        await edit(id);
        el("avDateClear").click();
        await wait("clear date draft", () => ready() && empty(id) && changed(id));
    }
    await save();
    await open();
    check(empty(single) && empty(ranged) && el("tableSave").disabled,"date clearing not persisted");
    el("tableClose").click();
    await wait("close date table", () => !el("database").open);
};
