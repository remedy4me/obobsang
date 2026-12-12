// Injected into the isolated smoke profile before tests/desktop.js.
window.runSyncSmoke = async (el, input, wait) => {
    const treeItem = title => [...el("items").querySelectorAll(".tree button")]
        .find(button => button.textContent === title);
    const read = async (title, text) => {
        const current = () => treeItem(title)?.getAttribute("aria-current") === "true";
        if (!current()) treeItem(title).click();
        await wait("sync reader " + title, () => current() && !el("editor").inert &&
            el("title").value === title && el("reader").innerText.includes(text));
    };
    const check = (ok, what) => {
        if (!ok) throw Error("sync " + what + " / " + el("localSyncStatus").textContent +
            " / " + el("localSyncSummary").textContent + " / " + el("localSyncError").textContent);
    };
    const idle = () => el("localSyncDialog")?.getAttribute("aria-busy") === "false";
    const preview = async () => {
        el("localSync").click();
        await wait("open sync review", () => el("localSyncDialog")?.open);
        input("localSyncPath", window.testLocalSync);
        el("localSyncPreview").click();
        await wait("sync scan", idle);
        check(!el("localSyncError").textContent, "failed to preview");
    };
    const close = async () => {
        el("localSyncClose").click();
        await wait("close sync review", () => !el("localSyncDialog"));
    };

    await wait("ready for sync workspace", () => !el("localSyncDialog") && !el("editor").inert);
    el("workspace").click();
    input("name", window.testLocalSync);
    el("confirm").click();
    await wait("import sync copy", () => !el("dialog").open && !el("editor").inert &&
        treeItem("同步样本冲突") && treeItem("同步样本更新") && !el("localSync").hidden);
    await read("同步样本冲突", "冲突原始正文");
    el("blocks").click();
    const field = () => el("fields").querySelector("textarea");
    await wait("edit local sync copy", () => el("blockEditor").open && !el("blockEditor").inert &&
        field()?.value === "冲突原始正文");
    field().value = "冲突本地正文";
    field().dispatchEvent(new Event("input"));
    el("blockSave").click();
    await wait("save local sync copy", () => !el("blockEditor").open &&
        el("reader").innerText.includes("冲突本地正文"));

    // The only mutation command takes no argument. Rust owns its temporary path.
    await window.__TAURI__.core.invoke("change_sync_fixture");
    await preview();
    const row = (kind, suffix) => el("localSyncChanges").querySelector(
        '.sync-change[data-kind="' + kind + '"][data-path$="' + suffix + '.sy"]');
    const update = row("update", "sync002")?.querySelector("input");
    const parent = row("added", "sync003")?.querySelector("input");
    const child = row("added", "sync004")?.querySelector("input");
    const conflict = () => row("conflict", "sync001");
    const choice = () => conflict()?.querySelector("select");
    check(update?.checked && parent && child && !parent.checked && !child.checked &&
        choice()?.value === "skip", "incorrect defaults");
    update.click();
    check(el("localSyncApply").disabled, "empty selection enabled");
    update.click();
    child.click();
    check(parent.checked && child.checked && el("localSyncAllAdded").checked, "missing ancestor");
    parent.click();
    check(!child.checked, "child still selected without parent");
    child.click();

    update.click();
    choice().value = "keep_local";
    choice().dispatchEvent(new Event("change"));
    el("localSyncPreview").click();
    await wait("repeat identical sync preview", idle);
    const rescanned = row("update", "sync002")?.querySelector("input");
    check(rescanned && rescanned !== update && !rescanned.checked && el("localSyncAllAdded").checked &&
        choice()?.value === "keep_local", "rescan lost exclusions or choices");
    rescanned.click();
    conflict().querySelector(".sync-compare").click();
    await wait("sync conflict details", idle);
    check(!el("localSyncCompare").hidden &&
        el("localSyncLocalBody").textContent.includes("冲突本地正文") &&
        el("localSyncSourceBody").textContent.includes("冲突源端正文"), "conflict bodies");
    el("localSyncCompareClose").click();
    choice().value = "use_source";
    choice().dispatchEvent(new Event("change"));
    el("localSyncApply").click();
    check(!el("localSyncDecision").hidden && el("localSyncConfirm").disabled &&
        el("localSyncReplacements").children.length === 1 &&
        el("localSyncReplacements").textContent.includes("sync001.sy"), "replacement confirmation");
    el("localSyncAcknowledge").click();
    el("localSyncConfirm").click();
    await wait("sync apply", idle);
    check(el("localSyncStatus").textContent.includes("已应用 4 项变化") &&
        !el("localSyncError").textContent, "apply selection");
    await close();

    await read("同步样本冲突", "冲突源端正文");
    el("history").click();
    await wait("local revision still available", () => el("dialog").open &&
        el("versions").innerText.includes("#2"));
    el("cancel").click();
    await read("同步样本更新", "更新源端正文");
    const branch = treeItem("同步新增父文档")?.parentElement.nextElementSibling;
    if (!branch?.classList.contains("branch") || !branch.contains(treeItem("同步新增子文档"))) {
        throw Error("sync added documents are missing their parent-child relationship");
    }
    await read("同步新增父文档", "新增父文档正文");
    await read("同步新增子文档", "新增子文档正文");
    await preview();
    check(el("localSyncStatus").textContent.startsWith("4 篇未变化") &&
        !el("localSyncChanges").childElementCount && el("localSyncApply").disabled, "repeated preview");
    await close();

    // Exercise errors without corrupting the real fixture or dispatching extra
    // mutations. Reuse the actual dialog, injecting only its two dependencies.
    const {openLocalSync} = await import(new URL("local_sync.js", document.baseURI).href);
    let token = "first", writes = 0, refreshes = 0;
    openLocalSync(async (op, args) => {
        if (op === "preview_local_sync") return {
            token, binding:false, unchanged:0, ready:1, changes:[
                {kind:"update", path:"a.sy", selectable:true},
                {kind:"conflict", path:"b.sy", selectable:true}
            ]
        };
        if (op === "apply_sync_selection" && args.token === "first") {
            throw Error("预览已过期，请重新预览");
        }
        if (op === "apply_sync_selection" && args.token === "second" && args.choices.length === 1 &&
            args.choices[0].path === "b.sy" && args.choices[0].action === "use_source") {
            writes++;
            return [42];
        }
        throw Error("unexpected sync request");
    }, 1, async ids => {
        if (ids.length !== 1 || ids[0] !== 42) throw Error("lost committed IDs");
        if (++refreshes === 1) throw Error("transient refresh failure");
    });
    input("localSyncPath", window.testLocalSync);
    el("localSyncPreview").click();
    await wait("sync retry fixture", idle);
    row("update", "a").querySelector("input").click();
    const replace = () => {
        const select = row("conflict", "b").querySelector("select");
        select.value = "use_source";
        select.dispatchEvent(new Event("change"));
        el("localSyncApply").click();
        check(!el("localSyncDecision").hidden && el("localSyncConfirm").disabled &&
            !el("localSyncAcknowledge").checked, "reused source acknowledgement");
        el("localSyncAcknowledge").click();
    };
    replace();
    el("localSyncConfirm").click();
    await wait("reject stale sync", idle);
    check(writes === 0 && refreshes === 0 && el("localSyncApply").disabled &&
        el("localSyncRetryRefresh").hidden && el("localSyncError").textContent.includes("预览已过期") &&
        el("localSyncPath").value === window.testLocalSync, "stale write confused with refresh failure");
    token = "second";
    el("localSyncPreview").click();
    await wait("changed sync preview", idle);
    check(el("localSyncNotice").textContent.includes("重新核对") &&
        !row("update", "a").querySelector("input").checked &&
        row("conflict", "b").querySelector("select").value === "skip", "stale choices carried over");
    replace();
    el("localSyncConfirm").click();
    await wait("sync failed refresh", idle);
    check(writes === 1 && refreshes === 1 && el("localSyncApply").disabled &&
        el("localSyncPreview").disabled && !el("localSyncRetryRefresh").hidden &&
        el("localSyncError").textContent.includes("已保存"), "missing refresh recovery");
    el("localSyncRetryRefresh").click();
    await wait("sync refresh retry", idle);
    check(writes === 1 && refreshes === 2 && !el("localSyncError").textContent &&
        el("localSyncRetryRefresh").hidden && !el("localSyncPreview").disabled, "refresh repeated write");
    await close();
};
