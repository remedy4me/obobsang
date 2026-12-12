// Run immediately after the ordinary heading search in tests/desktop.js.
// All advanced searches share the same dialog and temporary reader.
window.runSearchSmoke = async (el, input, wait) => {
    el("deepSearch").click();
    await wait("open fulltext", () => el("searchDialog")?.open && !el("searchSubmit").disabled);
    const choose = (id,value) => {
        el(id).value = value;
        el(id).dispatchEvent(new Event("change"));
    };
    const hit = () => el("searchResults").querySelector(".search-hit");
    const find = async (query, check) => {
        input("searchText",query);
        el("searchSubmit").click();
        await wait("fulltext "+query, () => !el("searchSubmit").disabled && check());
    };
    choose("searchMode","0");
    await find("暮色 正文", () => el("searchStatus").innerText.includes("跨块匹配") && hit());
    choose("searchMode","1");
    await find("((foo", () => el("searchStatus").innerText.includes("语法") && !hit());
    await find("alias:别名一", () => hit()?.querySelector("mark")?.textContent === "别名一");
    choose("searchMode","3");
    await find("加.\\s*正文", () => hit()?.querySelector("mark")?.textContent.includes("加粗"));
    choose("searchMode","1");
    choose("searchKind","NodeHeading");
    choose("searchSubtype","h2");
    choose("searchOrder","5");
    await find("暮色 OR 不存在", () => el("searchResults").querySelector("section h4")?.textContent.includes("阅读记录")
        && hit()?.dataset.block && hit().querySelector("mark")?.textContent === "暮色");
    hit().click();
    await wait("fulltext jump", () => !el("searchDialog")?.open && !el("editor").inert
        && el("reader").querySelector("h2")?.textContent === "暮色笔记");
};
