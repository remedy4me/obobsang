// Run last against the smoke database. The optional source IDs come from the
// template workspace and the guide notebook already imported in this window.
window.runNotebookSmoke = async (el,input,wait,sources) => {
    const books = () => [...el("book").options].filter(o => o.value);
    const id = () => el("book").value;
    const name = () => el("book").selectedOptions[0]?.textContent;
    const idle = () => !el("editor").inert && el("dialog").getAttribute("aria-busy") !== "true";
    const done = () => idle() && !el("dialog").open;
    const check = (ok,label) => {
        if (!ok) throw Error("Notebook " + label + " / " + name() + " / " + el("dialogError").textContent);
    };
    async function select(book) {
        el("book").value = book;
        el("book").dispatchEvent(new Event("change"));
        // onchange starts a queued transition. The select value alone changes
        // synchronously, before either the editor or workspace tools update.
        await new Promise(resolve => setTimeout(resolve,0));
        await wait("select notebook " + book, () => done() && id() === book && !el("tools").hidden);
    }
    async function show(button) {
        check(!el(button).hidden && !el(button).disabled,"missing " + button);
        el(button).click();
        await wait("open " + button, () => el("dialog").open && idle() && !el("confirm").disabled);
        check(el("dialogError").hidden,"previous error leaked");
    }
    function submit(value) {
        input("name",value);
        el("confirm").click();
    }
    async function duplicate(existing) {
        const count = books().length, before = id(), previous = name();
        submit(existing);
        await wait("reject duplicate " + existing, () => el("dialog").open && idle() &&
            !el("confirm").disabled && !el("dialogError").hidden && el("dialogError").textContent.includes("已存在"));
        check(el("name").value === existing && id() === before && name() === previous &&
            books().length === count,"duplicate changed selection or discarded input");
    }
    async function create(title,workspace) {
        const before = books();
        await show("add");
        if (!el("templates").hidden) {
            check(el("bookScope")?.value === "local","standalone must be the default");
        } else {
            check(!el("bookScope"),"standalone has workspace selector");
        }
        if (workspace) {
            el("bookScope").value = "workspace";
            el("bookScope").dispatchEvent(new Event("change"));
            await duplicate(name());
            check(el("bookScope").value === "workspace","duplicate reset workspace");
        }
        submit(title);
        el("confirm").click();
        await wait("create notebook " + title, () => done() && name() === title && el("editor").hidden);
        check(id() && !before.some(o => o.value === id()) && books().length === before.length + 1,
            "new notebook identity");
        check(el("templates").hidden !== workspace && el("localSync").hidden !== workspace,"wrong scope");
        return id();
    }
    async function rename(title,conflict) {
        const previous = name(), book = id(), count = books().length;
        await show("renameBook");
        check(el("name").value === previous,"rename not prefilled");
        if (conflict) await duplicate(conflict);
        submit(title);
        await wait("rename notebook " + title, () => idle() && (done() || !el("dialogError").hidden));
        check(done() && name() === title,"rename failed");
        check(id() === book && books().length === count,"rename changed notebook identity");
    }
    const metaMatches = title => name() === title && el("meta").textContent.includes(title) &&
        el("meta").textContent.includes("笔记本文档");
    async function openRoot(expectedId) {
        const book = id(), title = name();
        el("resources").click();
        await wait("notebook document action", () => idle() && el("dialog").open && el("notebookDocument"));
        el("notebookDocument").click();
        await wait("open notebook document " + book, () => done() && !el("editor").hidden &&
            id() === book && !el("search").value && metaMatches(title));
        check(el("move").disabled && el("remove").disabled,"root allowed move or trash");
        el("attributes").click();
        await wait("notebook document ID", () => idle() && el("attributeEditor").open && el("attrId").textContent);
        const block = el("attrId").textContent;
        check(/^[0-9]{14}-[0-9a-z]{7}$/.test(block) && (!expectedId || block === expectedId),
            "unexpected root ID " + block + " / " + expectedId);
        el("attrClose").click();
        await wait("close root attributes", () => !el("attributeEditor").open);
        return block;
    }
    async function restoreRoot(original) {
        el("history").click();
        const version = () => [...el("versions").querySelectorAll("button")]
            .find(button => button.querySelector("b")?.textContent === original);
        await wait("root history " + original, () => idle() && el("dialog").open && version());
        version().click();
        await wait("restore root " + original, () => done() && metaMatches(original) &&
            !el("title").hidden && !el("title").readOnly && el("title").value === original);
    }
    async function exerciseRoot(book,duplicateName) {
        const original = name(), plain = original + "普通", rich = original + "加粗";
        const block = await openRoot();
        check(!el("title").hidden && !el("title").readOnly && el("title").value === original,
            "initial root title");
        input("title",duplicateName);
        await wait("root rename conflict", () => done() && el("status").textContent.includes("保存失败") &&
            el("message").textContent.includes("已存在"));
        check(metaMatches(original) && el("title").value === duplicateName,"plain title draft lost");
        input("title",plain);
        await wait("root autosave", () => done() && metaMatches(plain) && el("status").textContent.includes("已保存"));
        await openRoot(block);
        check(el("title").value === plain,"plain root not persisted");
        await restoreRoot(original);

        el("editTitle").click();
        await wait("style notebook title", () => el("titleEditor").open && el("titlePartText").value === original);
        el("titleFormats").querySelector('[data-style="strong"]').click();
        input("titlePartText",duplicateName);
        el("titleSave").click();
        await wait("rich root conflict", () => el("titleEditor").open && !el("titleEditor").inert &&
            el("titleError").textContent.includes("已存在"));
        check(metaMatches(original) && el("titlePartText").value === duplicateName &&
            el("titleDraft").value === duplicateName,"rich title draft lost");
        input("titlePartText",rich);
        el("titleSave").click();
        await wait("sync styled root", () => done() && !el("titleEditor").open && metaMatches(rich));
        await openRoot(block);
        check(el("title").hidden && el("richTitle").querySelector("strong")?.textContent === rich,
            "rich root not persisted");
        await restoreRoot(original);
        check(id() === book,"root edits changed notebook");
    }
    async function exercise(book,source,label) {
        const title = label + "文档", body = "未保存的正文 · " + label;
        el("new").click();
        await wait("create document " + label, () => done() && !el("editor").hidden &&
            !el("body").readOnly && !el("move").disabled && !el("title").value);
        input("title",title);
        input("body",body);
        const sibling = source || "1";
        await rename(label + "改名",books().find(o => o.value === sibling).textContent);
        check(el("title").value === title && el("body").value === body &&
            el("meta").textContent.includes(name()),"rename lost draft or current note");
        await show("renameBook");
        input("name","放弃此次修改");
        el("cancel").click();
        await wait("cancel rename",done);
        check(name() === label + "改名","cancel changed name");

        // The move picker lists only notebooks sharing the note's workspace.
        el("move").click();
        await wait("inspect move targets", () => el("dialog").open && idle() && el("moveBook")?.options.length);
        const targets = [...el("moveBook").options].map(o => o.value);
        check(targets.includes(book) && targets.includes(sibling) &&
            targets.includes("1") === !source && sources.every(s => targets.includes(s) === (s === source)),
            "unexpected move targets " + targets);
        el("cancel").click();
        await wait("close move picker",done);
        await select(sibling);
        await select(book);
        check(!el("editor").hidden && name() === label + "改名" &&
            el("title").value === title && el("body").value === body,"draft failed to persist");
        await exerciseRoot(book,books().find(o => o.value === sibling).textContent);
    }

    check(new Set(sources).size === sources.length,"imported notebook IDs");
    for (const source of sources) {
        await select(source);
        const original = name(), label = "副本联测" + source;
        const guide = window.testGuide && source === sources.at(-1);
        if (guide) {
            input("search","siyuan://blocks/20210808180117-czj9bvb");
            el("search").dispatchEvent(new KeyboardEvent("keydown",{key:"Enter"}));
            await wait("show guide root",() => done() && !el("search").value && el("title").value === original);
            await openRoot("20210808180117-czj9bvb");
        }
        const before = el("body").value;
        await rename(label + "来源");
        if (guide) check(el("title").value === name() && el("body").value === before,"notebook document refresh");
        await rename(original);
        if (guide) check(el("title").value === original && el("body").value === before,"root restore");
        const book = await create(label,true);
        await exercise(book,source,label);
    }
    // With no optional fixtures, start from the original local notebook.
    if (!sources.length) await select("1");
    const local = await create("独立本联测",false);
    await exercise(local,null,"独立本联测");
    await show("add");
    check(!el("bookScope"),"scope selector leaked into local notebook");
    el("cancel").click();
    await wait("close notebook dialog",done);
};
