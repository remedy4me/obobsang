// Loaded exclusively in a disposable smoke profile by tests/package_desktop.py.
(async () => {
    const el = id => document.getElementById(id);
    const finish = error => window.__TAURI__.core.invoke("finish", {error});
    const wait = async (label, predicate) => {
        for (let i = 0; i < 200; i++) {
            if (predicate()) return;
            await new Promise(resolve => setTimeout(resolve, 50));
        }
        throw Error([label, el("message").textContent, el("dialogError").textContent, el("status").textContent].join(" / "));
    };
    const idle = () => !el("editor").inert && !el("dialog").inert;
    const submit = () => {
        el("workspace").click();
        el("name").value = window.packageFixture;
        el("name").dispatchEvent(new Event("input", {bubbles:true}));
        el("confirm").click();
    };
    try {
        await wait("ready", () => idle() && el("book").options.length === 2 && el("status").textContent === "本地工作区");
        submit();
        await wait("import archive", () => idle() && !el("dialog").open && el("title").value === "原始标题");
        el("title").value = "桌面已改名";
        el("title").dispatchEvent(new Event("input", {bubbles:true}));
        for (const [id, name] of [["packageTree","tree-"],["packageBook","book-"]]) {
            el("resources").click();
            await wait(id, () => idle() && el("dialog").open && el(id));
            el(id).click();
            await wait(name, () => idle() && !el("dialog").open &&
                el("message").textContent.includes(name) && el("message").textContent.endsWith(".sy.zip"));
        }
        submit();
        await wait("duplicate", () => idle() && el("dialog").open && !el("dialogError").hidden &&
            /ID|已经存在/.test(el("dialogError").textContent));
        if (el("book").options.length !== 3) throw Error("duplicate notebook added");
        await finish("");
    } catch(error) {
        await finish(String(error) + " " + error.stack);
    }
})();
