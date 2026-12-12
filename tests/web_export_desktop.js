(async () => {
    const el = id => document.getElementById(id);
    const finish = error => window.__TAURI__.core.invoke("finish", {error});
    const wait = async (label, predicate) => {
        for (let i = 0; i < 350; i++) {
            if (predicate()) return;
            await new Promise(resolve => setTimeout(resolve, 50));
        }
        throw Error([label, el("message").textContent, el("status").textContent, el("webStatus")?.textContent].join(" / "));
    };
    const idle = () => !el("editor").inert && !el("dialog").inert;
    const image = () => document.querySelector("#webImages input");
    const ready = count => el("webSave") && !el("webSave").disabled && image() &&
        el("webStatus").textContent.includes(count+" 篇");
    const open = async () => {
        el("export").click();
        await wait("preview", () => ready(1));
        if (image().checked || el("webLinks").checked) throw Error("resources not opt-in");
    };
    const save = async () => {
        el("webSave").click();
        await wait("saved", () => idle() && !el("webExport") && el("message").textContent.includes(".html"));
    };
    try {
        await wait("ready", () => idle() && el("status").textContent === "本地工作区");
        el("workspace").click();
        el("name").value = window.webFixture;
        el("name").dispatchEvent(new Event("input", {bubbles:true}));
        el("confirm").click();
        await wait("import", () => idle() && !el("dialog").open && el("title").value === "数学样本");
        await open();
        el("webFormat").value = "md";
        el("webFormat").dispatchEvent(new Event("change", {bubbles:true}));
        if (!el("webOptions").hidden || el("webSave").disabled) throw Error("Markdown unavailable");
        el("webCancel").click();
        await wait("cancel",()=>idle() && !el("webExport"));
        await open();
        await save();
        await open();
        image().click();
        el("webTree").click();
        await wait("tree preview",()=>ready(2));
        if (image().checked || !el("webPages").textContent.includes("附录示例")) throw Error("stale selection");
        image().click();
        await wait("select image",()=>el("webStatus").textContent.includes("已选 1 项"));
        await save();
        await finish("");
    } catch(error) {
        await finish(String(error)+" "+error.stack);
    }
})();
