// Loaded by the smoke feature only, with a fresh profile and synthetic source.
(async () => {
    const el = id => document.getElementById(id);
    const finish = error => window.__TAURI__.core.invoke("finish", {error});
    const wait = async (label, predicate) => {
        for (let i = 0; i < 250; i++) {
            if (predicate()) return;
            await new Promise(resolve => setTimeout(resolve, 50));
        }
        throw Error([label, el("message").textContent, el("dialogError").textContent,
            el("duplicateStatus")?.textContent, el("status").textContent].join(" / "));
    };
    const idle = () => !el("editor").inert && !el("dialog").inert;
    const rows = () => [...document.querySelectorAll("#items .tree button[aria-current]")];
    const ready = expected => el("duplicateConfirm") && !el("duplicateConfirm").disabled &&
        el("duplicateStatus").textContent.includes(expected+" 篇");
    try {
        await wait("ready", () => idle() && el("status").textContent === "本地工作区");
        el("workspace").click();
        el("name").value = window.duplicateFixture;
        el("name").dispatchEvent(new Event("input", {bubbles:true}));
        el("confirm").click();
        await wait("import", () => idle() && !el("dialog").open && rows().length === 2 &&
            el("title").value === "原始标题");
        el("duplicate").click();
        await wait("cancel preview", () => ready(1));
        el("duplicateCancel").click();
        await wait("cancel", () => idle() && !el("duplicateDialog") && rows().length === 2);
        for (const count of [1,2]) {
            el("duplicate").click();
            await wait("single preview", () => ready(1));
            if (count === 2) {
                el("duplicateTree").click();
                await wait("tree preview", () => ready(2));
            }
            el("duplicateConfirm").click();
            await wait("copied", () => idle() && !el("duplicateDialog") &&
                rows().length === (count === 1 ? 3 : 5) && el("title").value.startsWith("原始标题 (Duplicated "));
            rows().find(row => row.textContent === "原始标题").click();
            await wait("return", () => idle() && el("title").value === "原始标题");
        }
        await finish("");
    } catch (error) {
        await finish(String(error)+" "+error.stack);
    }
})();
