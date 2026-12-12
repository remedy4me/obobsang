// Runs in the isolated desktop smoke profile. Drive mutations through the UI,
// then inspect the stored AST so a stale preview cannot pass as a saved edit.
window.runTagSmoke = async (el, input, wait) => {
    const prefix = "桌测20261212";
    // Keep both movable siblings under a private virtual parent so changing
    // their order never moves a real label in an imported guide notebook.
    const old = prefix + "/甲", next = prefix + "/乙", sibling = old + "边界";
    const child = label => label + "/进度";
    const fixture = (n, title, other) => {
        const text = Data => ({Type:"NodeText", Data});
        const tag = TextMarkTextContent => ({Type:"NodeTextMark", TextMarkType:"tag", TextMarkTextContent});
        return {
            ID:"2026121200020" + n + "-tagdoc" + n, Type:"NodeDocument", Spec:"2", Properties:{title},
            Children:[{
                ID:"2026121200030" + n + "-tagrow" + n, Type:"NodeParagraph",
                Children:[text("普通正文"), tag(old), text("之间"), tag(other), text("末尾")]
            }]
        };
    };
    const docs = [fixture(1,"层级标签样本一",child(old)), fixture(2,"层级标签样本二",sibling)];
    const buttons = () => [...el("items").querySelectorAll("button[aria-current]")];
    const current = () => buttons().find(b => b.getAttribute("aria-current") === "true");
    const viewing = doc => !el("editor").inert && el("title").value === doc.Properties.title &&
        el("reader").querySelector('[data-block="' + doc.Children[0].ID + '"]');
    await wait("tag fixture import ready", () => !el("editor").inert && !el("blockEditor").open);
    const previous = current()?.textContent;
    const files = new DataTransfer();
    for (const doc of docs) files.items.add(new File([JSON.stringify(doc)],doc.ID + ".sy"));
    el("files").files = files.files;
    el("files").dispatchEvent(new Event("change"));
    await wait("import two tag documents", () => viewing(docs[1]));

    const read = action => window.__TAURI__.core.invoke("dispatch", {action});
    const ids = [];
    for (const doc of docs) ids.push((await read({op:"open_link",link:"siyuan://blocks/" + doc.ID})).id);
    const check = (ok, label) => {
        if (!ok) throw Error("tags " + label + " / " + (el("tagStatus")?.textContent || "") +
            " / " + (el("tagError")?.textContent || ""));
    };
    async function verify(label, removed = false) {
        const revisions = [];
        for (const [i,id] of ids.entries()) {
            const {revision} = await read({op:"get",id});
            const doc = await read({op:"document",id,revision});
            const leaves = doc.Children[0].Children;
            const tags = leaves.filter(n => n.TextMarkType === "tag").map(n => n.TextMarkTextContent);
            const expected = removed ? [] : [label];
            expected.push(i === 0 ? child(label) : sibling);
            check(doc.ID === docs[i].ID && JSON.stringify(tags) === JSON.stringify(expected),
                "stored labels " + JSON.stringify(tags) + " expected " + JSON.stringify(expected));
            check(leaves.filter(n => n.Type === "NodeText").map(n => n.Data).join("") === "普通正文之间末尾",
                "ordinary content changed");
            revisions.push(revision);
        }
        return revisions.join(",");
    }
    const idle = () => el("tagManager")?.getAttribute("aria-busy") === "false";
    const row = label => el("tagManager")?.querySelector('.tag-row[data-label="' + label + '"]');
    const exact = label => row(label)?.querySelector('input[type="checkbox"]');
    const canUndo = () => el("tagUndo") && !el("tagUndo").hidden && !el("tagUndo").disabled;
    // Writes reset the filter. Reapply it before looking up a row in the
    // paged list, even when the guide notebook contains many other tags.
    const afterWrite = async (label, undoable) => {
        await wait(label, () => idle() && Boolean(canUndo()) === undoable && el("tagImpact").hidden);
        check(!el("tagError").textContent, label);
        input("tagFilter",prefix);
    };
    const open = async () => {
        el("manageTags").click();
        await wait("open tag manager", () => idle() && el("tagManager").open);
        input("tagFilter",prefix);
        await wait("filter imported tags", () => idle() && row(old) && row(child(old)) && row(sibling));
    };
    const close = async () => {
        el("tagClose").click();
        await wait("close tag manager", () => !el("tagManager") && !el("editor").inert);
    };
    async function preview(rename) {
        if (rename) {
            row(old).querySelector("button").click();
            await wait("tag rename form", () => idle() && el("tagNewName") && !el("tagNewName").disabled);
            input("tagNewName",next);
            el("tagRenamePreview").click();
        } else {
            exact(old).click();
            check(exact(old).checked && !exact(child(old)).checked && !exact(sibling).checked, "non-exact selection");
            el("tagRemovePreview").click();
        }
        await wait("tag impact preview", () => idle() && el("tagImpact") && !el("tagImpact").hidden &&
            el("tagConfirm") && !el("tagConfirm").disabled);
        const impact = [...el("tagImpact").querySelectorAll(".tag-impact-note")];
        check(impact.length === 2 && ids.every((id,i) => impact.some(node =>
            Number(node.dataset.note) === id && Number(node.dataset.count) === (rename && i === 0 ? 2 : 1))),
            "wrong impact " + el("tagImpact").textContent);
    }
    const undo = async () => {
        check(canUndo(), "undo unavailable");
        el("tagUndo").click();
        await afterWrite("undo batch tag edit",false);
        check(exact(old) && !exact(old).disabled && row(child(old)) && !row(next), "missing restored rows");
        await verify(old);
    };

    const scope = el("book").value;
    const selectBook = async value => {
        const before = current();
        el("book").value = String(value);
        el("book").dispatchEvent(new Event("change"));
        await wait("set tag test scope", () => !el("editor").inert && !before?.isConnected);
    };
    const initial = await verify(old);
    await open();
    await preview(true);
    check(await verify(old) === initial, "rename preview wrote revisions");
    el("tagBack").click();
    await wait("cancel rename preview", () => idle() && (!el("tagImpact") || el("tagImpact").hidden));
    await close();
    check(await verify(old) === initial, "cancel wrote revisions");

    await open();
    await preview(true);
    el("tagConfirm").click();
    await afterWrite("hierarchical tag rename",true);
    check(row(next) && row(child(next)) && !row(old) && !row(child(old)) && row(sibling), "renamed rows");
    await verify(next);
    await undo();
    await preview(false);
    el("tagConfirm").click();
    await afterWrite("exact removal",true);
    check(exact(old)?.disabled && row(child(old)) && row(sibling), "exact removal lost virtual parent");
    await verify(old,true);
    const priorRow = row(child(old));
    el("tagReload").click();
    await wait("reload tags without losing undo", () => idle() && row(child(old)) &&
        row(child(old)) !== priorRow && el("tagFilter").value === prefix && canUndo());
    await undo();

    // All-notebooks can include multiple workspaces and forbid sorting.
    if (!scope) {
        await close();
        await selectBook((await read({op:"get",id:ids[0]})).book);
        await open();
    }
    const revisions = await verify(old);
    const labelButton = label => row(label)?.querySelector("button");
    const before = (a,b) => Boolean(row(a)?.compareDocumentPosition(row(b)) & Node.DOCUMENT_POSITION_FOLLOWING);
    const [first,second] = before(old,sibling) ? [old,sibling] : [sibling,old];
    function unfilter(label) {
        labelButton(label).click();
        check(el("tagMoveUp").disabled && el("tagMoveDown").disabled &&
            !labelButton(label).draggable, "sorting enabled under a filter");
        input("tagFilter","");
        // The unfiltered guide can span several pages.
        while (!row(child(old)) || !row(sibling)) {
            const more = el("tagTree").querySelector(":scope > button");
            check(more, "missing tag order page");
            const count = el("tagTree").childElementCount;
            more.click();
            check(el("tagTree").childElementCount > count || !more.isConnected, "stalled tag pagination");
        }
        labelButton(label).click();
    }
    async function move(id, a, b) {
        check(!el(id).disabled, id + " disabled " + el("tagOrderHint").textContent);
        el(id).click();
        await wait(id, () => idle() && el("tagStatus").textContent.includes("顺序已更新"));
        input("tagFilter",prefix);
        check(before(a,b) && before(old,child(old)) && (a !== old || before(child(old),b)),
            id + " misplaced a subtree");
    }
    unfilter(second);
    await move("tagMoveUp",second,first);
    await close();
    await open();
    check(before(second,first), "tag order lost on reopening");
    unfilter(second);
    check(el("tagMoveUp").disabled, "first sibling can move past its parent");
    await move("tagMoveDown",first,second);
    await close();
    await open();
    check(before(first,second), "failed to restore tag order");

    unfilter(sibling);
    const source = labelButton(sibling);
    const target = row(child(old));
    check(source.draggable, "unfiltered label is not draggable");
    const transfer = new DataTransfer();
    const drag = (node,type) => node.dispatchEvent(new DragEvent(type,{
        bubbles:true, cancelable:true, dataTransfer:transfer,
        clientY:target.getBoundingClientRect().top + 1
    }));
    drag(source,"dragstart");
    drag(target,"dragover");
    drag(target,"drop");
    check(idle() && el("tagError").textContent.includes("同级标签") && before(first,second),
        "cross-level drop not rejected");
    drag(source,"dragend");
    // Exercise both drop zones as well as the keyboard-accessible buttons.
    async function place(after) {
        unfilter(second);
        const handle = labelButton(second);
        const zone = row(first);
        const box = zone.getBoundingClientRect();
        const transfer = new DataTransfer();
        const event = (node,type) => node.dispatchEvent(new DragEvent(type,{
            bubbles:true, cancelable:true, dataTransfer:transfer,
            clientY:after ? box.bottom - 2 : box.top + 2
        }));
        event(handle,"dragstart");
        event(zone,"dragover");
        check(zone.dataset.drop === (after ? "after" : "before"), "drop direction");
        event(zone,"drop");
        event(handle,"dragend");
        await wait("sibling drop", () => idle() && el("tagStatus").textContent.includes("顺序已更新"));
        input("tagFilter",prefix);
        check(before(first,second) === after && before(old,child(old)), "sibling drop misplaced subtree");
    }
    input("tagFilter",prefix);
    await place(false);
    await place(true);
    check(await verify(old) === revisions, "sorting rewrote documents");
    input("tagFilter",prefix);
    row(child(old)).querySelector("button").click();
    const location = () => el("tagManager")?.querySelector('.tag-location[data-note="' + ids[0] +
        '"][data-block="' + docs[0].Children[0].ID + '"]');
    await wait("tag block location", () => idle() && location());
    location().click();
    await wait("jump from tag to first document", () => !el("tagManager")?.open && viewing(docs[0]));
    for (const doc of docs) {
        if (!viewing(doc)) {
            input("search","siyuan://blocks/" + doc.ID);
            el("search").dispatchEvent(new KeyboardEvent("keydown",{key:"Enter",bubbles:true}));
            await wait("open temporary tag document", () => viewing(doc));
        }
        check(viewing(doc), "refuse to retire another note");
        el("remove").click();
        await wait("retire temporary tag document", () => !el("editor").inert && el("title").value !== doc.Properties.title);
    }
    if (el("book").value !== scope) await selectBook(scope);
    const prior = previous && buttons().find(b => b.textContent === previous);
    if (prior && current() !== prior) {
        prior.click();
        await wait("restore previous note after tag test", () => !el("editor").inert && current()?.textContent === previous);
    }
};
