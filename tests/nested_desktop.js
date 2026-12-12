// Smoke-only, with the same native fixture as nested_compat.py.
window.runNestedSmoke = async (el, wait) => {
    const fixture = JSON.parse(window.nestedSource);
    const items = () => [...el("items").querySelectorAll("button[aria-current]")];
    const current = () => items().find(b => b.getAttribute("aria-current") === "true");
    const check = (ok, message) => {
        if (!ok) throw Error("Nested: " + message + " / " + el("blockError").textContent);
    };
    const ready = () => el("blockEditor").open && !el("blockEditor").inert && !el("multiBlockDialog");
    const parts = path => [...el("fields").querySelectorAll('textarea[data-paragraph="' + path + '"]')];
    const field = path => parts(path)[0];
    const value = path => parts(path).map(node => node.value).join("");
    const set = (node, text) => {
        node.value = text;
        node.dispatchEvent(new Event("input",{bubbles:true}));
    };
    const choose = async (index, path) => {
        el("blockList").children[index].click();
        await wait("select container " + path, () => ready() && field(path));
        field(path).focus();
    };
    const split = (path, offset) => {
        const node = field(path);
        node.focus();
        node.setSelectionRange(offset,offset);
        check(!el("splitBlock").disabled, "disabled split " + path);
        el("splitBlock").click();
    };

    await wait("nested import ready", () => !el("editor").inert && !el("blockEditor").open);
    const previous = current()?.textContent;
    const files = new DataTransfer();
    files.items.add(new File([window.nestedSource], fixture.ID + ".sy"));
    el("files").files = files.files;
    el("files").dispatchEvent(new Event("change"));
    await wait("nested source", () => !el("editor").inert && el("title").value === fixture.Properties.title);
    el("blocks").click();
    await wait("nested task editor", () => ready() && field("0.0.1"));
    const original = field("0.0.1").dataset.block;
    field("0.0.1").focus();
    check(el("joinPrevious").disabled && !el("paragraphScope").hidden, "cannot merge through checkbox");
    const initial = field("0.0.1");
    el("blockCommit").click();
    await wait("no-op save retains nested editor", () => ready() && field("0.0.1") && initial !== field("0.0.1"));
    set(field("0.0.1"),"甲🌱乙改");
    split("0.0.1",3);
    const divided = () => ready() && value("0.0.2") === "乙改" && value("0.0.3") === "接续";
    await wait("nested split",divided);
    const next = field("0.0.2");
    const created = next.dataset.block;
    check(next === document.activeElement && next.selectionStart === 0 && next.selectionEnd === 0, "lost caret");
    check(created !== original && field("0.0.1").dataset.block === original &&
        value("0.0.4.0.0") === "内层条目" && value("0.1.1") === "下一项", "task item boundaries");
    el("joinPrevious").click();
    const merged = () => ready() && value("0.0.1") === "甲🌱乙改" && value("0.0.2") === "接续";
    await wait("nested join",merged);
    el("blockUndo").click();
    await wait("undo nested join",divided);
    check(field("0.0.2").dataset.block === created && !el("joinPrevious").disabled, "restore split identity");
    el("blockRedo").click();
    await wait("redo nested join",merged);

    const tail = field("0.0.2");
    tail.focus();
    set(tail,"接续稿");
    el("multiBlockOpen").click();
    await wait("nested selection", () => el("multiBlockDialog")?.open);
    const preview = el("multiBlockText");
    check(preview.children.length === 2 && preview.textContent === "甲🌱乙改接续稿", "draft or scope mismatch");
    el("multiBlockSelectAll").click();
    const strong = el("multiBlockFormats").querySelector('button[data-style="strong"]');
    await wait("enable nested strong", () => !strong.disabled);
    strong.click();
    await wait("apply nested style", () => ready() && value("0.0.2") === "接续稿" &&
        el("reader").querySelector("strong"));
    check([...el("reader").querySelectorAll("strong")].map(n=>n.textContent).join("") ===
        "甲🌱乙改接续稿", "escaped task boundary");

    await choose(1,"1.2");
    const linked = field("1.2");
    set(linked,"中段草稿");
    el("joinPrevious").click();
    await wait("protect referenced paragraph", () => ready() && el("blockError").textContent.includes("引用"));
    check(field("1.2") === linked && linked.value === "中段草稿", "failed merge dropped draft");
    set(linked,"中段");
    split("1.1",1);
    await wait("split after quote marker", () => ready() && value("1.2") === "段" && value("1.3") === "中段");
    el("joinPrevious").click();
    await wait("join inside quote", () => ready() && value("1.1") === "前段" && !field("1.3"));

    await choose(2,"2.2");
    split("2.2",2);
    await wait("split styled heading", () => ready() && value("2.2") === "甲&" && value("2.3") === "乙");
    el("joinPrevious").click();
    await wait("join back to heading", () => ready() && value("2.2") === "甲&乙" && value("2.3") === "结尾");
    check(el("blockList").children.length === 4, "unexpected top-level change");
    el("blockSave").click();
    await wait("leave nested editor", () => !el("blockEditor").open && !el("editor").inert);
    check(el("reader").querySelector("h2")?.textContent === "甲&乙", "heading level or entities changed");
    el("remove").click();
    await wait("retire nested fixture", () => !el("editor").inert && el("title").value !== fixture.Properties.title);
    const prior = previous && items().find(b => b.textContent === previous);
    if (prior) {
        prior.click();
        await wait("restore before nested", () => !el("editor").inert && current()?.textContent === previous);
    }
};
