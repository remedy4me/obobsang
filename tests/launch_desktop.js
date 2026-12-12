// Used only by the smoke build in tests/launch_desktop.py.
(async () => {
    const el = id => document.getElementById(id);
    const finish = error => window.__TAURI__.core.invoke("finish", {error});
    const mode = window.launchScenario;
    async function until(label, test) {
        for (let i = 0; i < 140; i++) {
            if (test()) return;
            await new Promise(resolve => setTimeout(resolve, 50));
        }
        throw Error([mode, label, el("message")?.innerText, el("launchError")?.innerText].join(" / "));
    }
    try {
        if (mode === "link") {
            await until("block target", () => el("title").value === "启动样本" &&
                el("reader").innerText.includes("原始内容") && !el("launchDialog"));
        } else {
            await until("review", () => el("launchDialog")?.open);
            const markdown = mode === "markdown";
            const expected = markdown ? "文档 #+% 1" : "启动样本";
            const content = markdown ? "重点" : "原始内容";
            if (el("launchHeading").textContent !== expected ||
                !el("launchPreview").textContent.includes(content)) throw Error("incorrect preview");
            if (mode === "cancel") {
                el("launchCancel").click();
                await until("cancel", () => !el("launchDialog"));
                if (!el("editor").hidden) throw Error("unexpected write on cancellation");
            } else {
                if (mode === "existing") {
                    if (el("launchImport") || !el("launchNote").textContent.includes("内容相同"))
                        throw Error("unexpected duplicate import");
                    el("launchExisting").click();
                } else {
                    if (!el("launchBook").value || el("launchExisting")) throw Error("no destination");
                    el("launchImport").click();
                }
                await until("open saved note", () => !el("launchDialog") &&
                    el("title").value === expected && el("reader").innerText.includes(content));
            }
        }
        await finish("");
    } catch (e) {
        await finish(String(e));
    }
})();
