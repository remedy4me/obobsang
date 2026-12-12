// Loaded only by the isolated desktop smoke profile.
window.runTableSpanSmoke = async (el, input, wait) => {
    const text = Data => ({Type:"NodeText",Data});
    const bold = TextMarkTextContent => ({Type:"NodeTextMark",TextMarkType:"strong",TextMarkTextContent});
    const cell = (...Children) => ({Type:"NodeTableCell",Children});
    const row = (...Children) => ({Type:"NodeTableRow",Children});
    const source = {...cell(text("- "),bold("清单")), TableCellRich:{spec:1,format:"kramdown",content:"- **清单**"}};
    const fixture = {
        ID:"20261216000000-span000",Type:"NodeDocument",Spec:"4",Properties:{title:"普通表格合并测试"},
        Children:[{ID:"20261216000001-span001",Type:"NodeTable",Properties:{"custom-sy-table-rich":"1"},
            Children:[
                {Type:"NodeTableHead",Children:[row(cell(text("甲")),cell(text("乙")),cell(text("丙")))]},
                row(cell(text("左"),bold("上")),cell(text("右上")),cell()),
                row(cell(text("左下")),cell(text("右下")),source)
            ]}]
    };
    const previous = () => el("items").querySelector('button[aria-current="true"]')?.textContent;
    const before = previous();
    const files = new DataTransfer();
    files.items.add(new File([JSON.stringify(fixture)],fixture.ID + ".sy"));
    el("files").files = files.files;
    el("files").dispatchEvent(new Event("change"));
    const reader = selector => el("reader").querySelector("table " + selector);
    const ready = () => el("blockEditor").open && !el("blockEditor").inert;
    const field = (row, col, index = "") => document.querySelector('#tableEdit input[data-row="' +
        row + '"][data-column="' + col + '"]' + (index === "" ? "" : '[data-fragment="' + index + '"]'));
    const fill = (target, value) => {
        target.value = value;
        target.dispatchEvent(new Event("input"));
    };
    const resize = (r,c) => {
        field(1,0).click();
        input("tableMergeRows",String(r));
        input("tableMergeColumns",String(c));
    };
    const stripe = name => document.querySelector("#tableEdit [data-" + name + "]");
    await wait("span import", () => !el("editor").inert && el("title").value === fixture.Properties.title &&
        reader(".rich-projection strong")?.textContent === "清单");
    el("blocks").click();
    await wait("span fields", () => ready() && field(1,0,1) && field(2,2,1));
    fill(field(1,0,1),"粗体 & 值");
    fill(field(2,2,1),"**不合法**");
    resize(2,3);
    if (!el("tableMerge").disabled) throw Error("rich source merge enabled");
    resize(2,2);
    el("tableMerge").click();
    await wait("bad source rollback", () => ready() && el("blockError").textContent &&
        !reader("td[rowspan]") && field(1,0,1)?.value === "粗体 & 值");
    fill(field(2,2,1),"新清单");
    el("tableMerge").click();
    await wait("span merge", () => ready() && reader('td[rowspan="2"][colspan="2"] strong')?.textContent === "粗体 & 值" &&
        reader(".rich-projection strong")?.textContent === "新清单" && !field(2,1));
    stripe('insert-row="2"').click();
    await wait("extend rows", () => ready() && reader('td[rowspan="3"]'));
    stripe('insert-column="1"').click();
    await wait("extend columns", () => ready() && reader('td[rowspan="3"][colspan="3"]') && field(3,3,1));
    const confirmBefore = window.confirm;
    try {
        window.confirm = () => true;
        stripe('delete-row="1"').click();
        await wait("promote row", () => ready() && reader('td[rowspan="2"][colspan="3"]'));
        stripe('delete-column="0"').click();
        await wait("promote column", () => ready() && reader('td[rowspan="2"][colspan="2"]') && field(1,0,1));
    } finally { window.confirm = confirmBefore; }
    field(1,0).click();
    el("tableSplit").click();
    await wait("split", () => ready() && !reader("td[rowspan]") && field(2,1) &&
        field(1,0,1)?.value === "粗体 & 值");
    el("blockUndo").click();
    await wait("undo split", () => ready() && reader('td[rowspan="2"][colspan="2"]') && !field(2,1));
    el("blockSave").click();
    await wait("close table editor", () => !el("blockEditor").open && !el("editor").inert);
    el("remove").click();
    await wait("retire span fixture", () => !el("editor").inert && el("title").value !== fixture.Properties.title);
    const prior = [...el("items").querySelectorAll("button[aria-current]")].find(b => b.textContent === before);
    if (prior && before !== previous()) {
        prior.click();
        await wait("return after table", () => !el("editor").inert && previous() === before);
    }
};
