// Injected only by the smoke build with a private disposable profile.
(async () => {
    const el = id => document.getElementById(id);
    const find = selector => document.querySelector("#cardBrowser " + selector);
    const finish = error => window.__TAURI__.core.invoke("finish", {error});
    const wait = async (label, test) => {
        for (let i = 0; i < 120; i++) {
            if (test()) return;
            await new Promise(resolve => setTimeout(resolve, 50));
        }
        throw Error([label, el("message")?.innerText, el("dialogError")?.innerText, el("cardBrowser")?.innerText].join(" / "));
    };
    const first = () => find('.cardManage[data-direction="forward"]');
    const second = () => find('.cardManage[data-direction="reverse"]');
    const ready = () => first() && !el("cardBrowser").inert && !el("qaSave");
    async function chooseDoc(index) {
        const docs = el("qaDoc");
        docs.value = [...docs.options].find(item => item.textContent === "Sample " + index).value;
        docs.dispatchEvent(new Event("change"));
        await wait("source blocks " + index, () => el("qaBlocks").options.length === 2);
    }
    async function change(action) {
        first().click();
        const target = find('[data-change="' + action + '"]');
        if (!target) throw Error("missing " + action);
        target.click();
        await wait(action, ready);
    }
    try {
        await wait("bootstrap", () => el("book").options.length > 1 && el("status").innerText !== "正在读取…");
        el("workspace").click();
        el("name").value = window.cardEditFixture;
        el("name").dispatchEvent(new Event("input"));
        el("confirm").click();
        await wait("import", () => !el("editor").inert && !el("dialog").open && !el("cards").hidden);
        el("cards").click();
        await wait("browser", () => el("cardBrowser")?.open && el("qaNew"));
        el("qaNew").click();
        await wait("picker", () => el("qaDoc")?.options.length === 2);
        await chooseDoc(0);
        el("qaCollect").click();
        if (!el("qaSave").disabled) throw Error("accepted question only");
        el("qaCollect").click();
        await chooseDoc(1);
        el("qaCollect").click();
        el("qaDirection").value = "bidirectional";
        el("qaSave").click();
        await wait("two directions", () => ready() && second());
        first().click();
        el("qaEdit").click();
        const lines = el("qaParts").children;
        if (lines.length !== 3 || !lines[2].innerText.includes("Mars")) throw Error("lost second answer");
        lines[2].querySelector("button").click();
        if (!lines[1].innerText.includes("Mars")) throw Error("answer reorder");
        el("qaDirection").value = "reverse";
        el("qaSave").click();
        await wait("reverse only", () => !el("qaSave") && !first() && second());
        second().click();
        el("qaEdit").click();
        el("qaDirection").value = "bidirectional";
        el("qaSave").click();
        await wait("restore both", () => ready() && second());
        for (const action of ["suspend", "resume", "bury", "unbury"]) await change(action);
        second().click();
        el("cardRemove").click();
        el("cardConfirmRemove").click();
        await wait("remove one direction", () => ready() && !second());
        first().click();
        el("qaEdit").click();
        if (!el("qaDirection").options[2].disabled) throw Error("removed direction can be reactivated");
        el("cardBrowser").close();
        await wait("close management", () => !el("cardBrowser"));
        el("new").click();
        await wait("plain note", () => !el("editor").hidden && !el("editor").inert &&
            !el("body").readOnly && !el("body").value);
        el("body").value = "新的问题\n\n保留 **原文**";
        el("body").dispatchEvent(new Event("input",{bubbles:true}));
        el("cards").click();
        await wait("explicit conversion", () => el("cardPrepare") && el("cardBrowser").open);
        if (el("body").readOnly) throw Error("browsing mutated the note");
        el("cardPrepare").click();
        await wait("paragraph IDs", () => el("cardBrowser")?.open &&
            el("cardBlock")?.options.length===3 && el("body").readOnly);
        if (!el("reader").innerText.includes("保留 **原文**")) throw Error("raw source lost");
        await finish("");
    } catch (error) {
        await finish(String(error));
    }
})();
