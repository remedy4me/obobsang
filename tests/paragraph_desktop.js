// Injected only in the temporary desktop smoke profile.
window.runParagraphSmoke = async (el, input, wait) => {
    const text = Data => ({Type:"NodeText", Data});
    const paragraph = (n, ...Children) => ({
        Type:"NodeParagraph", ID:"2026121200010" + n + "-para00" + n, Children
    });
    const fixture = {
        ID:"20261212000100-paradoc", Type:"NodeDocument", Spec:"2", Properties:{title:"跨段编辑验证"},
        Children:[
            paragraph(1, text("前🌱甲")),
            paragraph(2, text("乙丙后")),
            paragraph(3, text("左"), {Type:"NodeTextMark", TextMarkType:"tag", TextMarkTextContent:"保护"}, text("右")),
            paragraph(4, text("晨🌙夜"))
        ]
    };
    const check = (condition, label) => {
        if (!condition) throw Error("paragraph " + label + " / " +
            (el("multiBlockStatus")?.textContent || "") + " / " + el("blockError").textContent);
    };
    const buttons = () => [...el("items").querySelectorAll("button[aria-current]")];
    const current = () => buttons().find(b => b.getAttribute("aria-current") === "true");
    await wait("paragraph import ready", () => !el("editor").inert && !el("blockEditor").open);
    const previous = current()?.textContent;
    const files = new DataTransfer();
    files.items.add(new File([JSON.stringify(fixture)],fixture.ID + ".sy"));
    el("files").files = files.files;
    el("files").dispatchEvent(new Event("change"));
    await wait("paragraph fixture", () => !el("editor").inert &&
        el("title").value === fixture.Properties.title && el("reader").textContent.includes("晨🌙夜"));

    const opened = () => el("multiBlockDialog")?.open;
    const ready = () => el("blockEditor").open && !el("blockEditor").inert && !el("multiBlockDialog");
    const list = () => el("blockList").children;
    const selected = i => list()[i]?.getAttribute("aria-current") === "true";
    const field = () => el("fields").querySelector("textarea");
    const bold = () => [...el("reader").querySelectorAll("strong")].map(n => n.textContent).join("");
    const row = i => el("multiBlockText")?.querySelector('.multi-block-row[data-index="' + i + '"]');
    const fragments = i => [...row(i).querySelectorAll("span[data-index]")];
    const strong = () => el("multiBlockFormats").querySelector('button[data-style="strong"]');
    const open = async () => {
        el("multiBlockOpen").click();
        await wait("multi paragraph preview", () => opened() && row(0) && row(1));
    };
    function select(first, start, last, end) {
        const range = document.createRange();
        range.setStart(first.firstChild, start);
        range.setEnd(last.firstChild, end);
        const selection = window.getSelection();
        selection.removeAllRanges();
        selection.addRange(range);
        document.dispatchEvent(new Event("selectionchange"));
    }
    async function toggle(first, start, last, end, expected) {
        select(first, start, last, end);
        await wait("valid multi paragraph selection", () => !strong().disabled);
        strong().click();
        await wait("multi paragraph toggle " + expected, () => ready() &&
            !el("blockUndo").disabled && bold() === expected && list()[0].textContent.includes("前🌱甲改"));
    }

    el("blocks").click();
    await wait("paragraph editor", () => ready() && selected(0) && field()?.value === "前🌱甲");
    // A draft changes the UTF-16 offsets in the first row. Format it and
    // the second row as one revision, without explicitly saving the draft.
    field().value = "前🌱甲改";
    field().dispatchEvent(new Event("input", {bubbles:true}));
    await open();
    check(fragments(0)[0].textContent === "前🌱甲改", "stale preview");
    await toggle(fragments(0)[0], "前🌱".length, fragments(1)[0], 2, "甲改乙丙");
    el("blockUndo").click();
    await wait("undo format and draft together", () => ready() && !el("blockRedo").disabled &&
        !bold() && field()?.value === "前🌱甲" && !list()[0].textContent.includes("改"));
    el("blockRedo").click();
    await wait("redo format and draft together", () => ready() && bold() === "甲改乙丙" &&
        list()[0].textContent.includes("前🌱甲改"));
    await open();
    const a = fragments(0).find(span => span.textContent === "甲改");
    const b = fragments(1).find(span => span.textContent === "乙丙");
    check(a && b, "formatted fragments missing");
    await toggle(a, 0, b, 2, "");

    await open();
    check(row(2)?.querySelector("span[data-special]"), "tag not protected");
    el("multiBlockSelectAll").click();
    await wait("tag interrupts multi paragraph formatting", () => strong().disabled &&
        el("multiBlockStatus").textContent.includes("选区包含标签"));
    strong().click();
    check(opened() && !bold(), "formatted across tag");
    el("multiBlockCancel").click();
    await wait("leave multi paragraph preview", ready);

    list()[3].click();
    await wait("choose split block", () => ready() && selected(3) && field()?.value === "晨🌙夜");
    const original = el("blockId").textContent;
    field().focus();
    field().setSelectionRange("晨🌙".length, "晨🌙".length);
    const splitKey = composing => field().dispatchEvent(new KeyboardEvent("keydown",
        {key:"Enter", ctrlKey:true, bubbles:true, isComposing:composing, cancelable:true}));
    splitKey(true);
    check(ready() && list().length === 4, "premature split while composing");
    splitKey(false);
    await wait("split after supplementary character", () => ready() && list().length === 5 &&
        selected(4) && field()?.value === "夜" && list()[3].textContent.endsWith("晨🌙"));
    check(document.activeElement === field() && !field().selectionStart && !field().selectionEnd,
        "caret outside new paragraph");
    const created = el("blockId").textContent;
    check(created !== original && /^\d{14}-[a-z0-9]{7}$/.test(created), "split identity");
    el("blockBookmark").value = "保留书签";
    el("joinPrevious").click();
    await wait("protect draft on failed join", () => ready() && el("blockError").textContent.includes("书签"));
    check(list().length === 5 && selected(4) && el("blockBookmark").value === "保留书签",
        "lost draft after join failure");
    el("blockBookmark").value = "";
    el("joinPrevious").click();
    await wait("join and select preceding paragraph", () => ready() && list().length === 4 &&
        selected(3) && el("blockId").textContent === original && list()[3].textContent.endsWith("晨🌙夜"));
    el("blockUndo").click();
    await wait("undo join", () => ready() && list().length === 5 && selected(4) &&
        el("blockId").textContent === created && field()?.value === "夜");
    el("blockRedo").click();
    await wait("redo join", () => ready() && list().length === 4 && selected(3) &&
        list()[3].textContent.endsWith("晨🌙夜"));
    el("blockSave").click();
    await wait("close paragraph editor", () => !el("blockEditor").open && !el("editor").inert);
    check(el("title").value === fixture.Properties.title && !bold() &&
        ["前🌱甲改","乙丙后","保护","晨🌙夜"].every(part => el("reader").textContent.includes(part)),
        "unexpected final text");
    el("remove").click();
    await wait("retire paragraph fixture", () => !el("editor").inert && el("title").value !== fixture.Properties.title);
    const prior = previous && buttons().find(b => b.textContent === previous);
    if (prior && prior !== current()) {
        prior.click();
        await wait("restore previous note", () => !el("editor").inert && current()?.textContent === previous);
    }
};
