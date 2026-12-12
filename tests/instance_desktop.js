// tests/instance_desktop.py acknowledges each step after the headless
// secondary process exits and the expected on-disk state is verified.
(async () => {
    const el = id => document.getElementById(id);
    const step = step => window.__TAURI__.core.invoke("instance_step", {step});
    const finish = error => window.__TAURI__.core.invoke("finish", {error});
    const check = (condition, label) => {
        if (!condition) throw Error([label, el("status")?.textContent, el("message")?.textContent,
            el("launchHeading")?.textContent, el("launchError")?.textContent].join(" / "));
    };
    async function wait(label, test) {
        for (let i = 0; i < 160; i++) {
            if (test()) return;
            await new Promise(resolve => setTimeout(resolve, 50));
        }
        check(false, label);
    }
    const input = (id, value) => {
        el(id).value = value;
        el(id).dispatchEvent(new Event("input", {bubbles:true}));
    };
    const preview = (title, content) => el("launchDialog")?.open &&
        el("launchHeading").textContent === title && el("launchPreview").textContent.includes(content) &&
        el("launchImport") && !el("launchImport").disabled;
    const native = () => !el("editor").inert && !el("launchDialog") &&
        el("title").value === "转发样本" && el("reader")
            .querySelector('[data-block="20261212000000-queue02"]')?.textContent.includes("转发目标");
    const list = () => window.__TAURI__.core.invoke("dispatch", {
        action:{op:"list", book:null, query:"", trash:false, offset:0}
    });
    try {
        if ((await list()).length === 2) {
            await wait("recreated main window opened forwarded link", native);
            await step("reopened");
            return await finish("");
        }
        await wait("empty primary", () => el("book").options.length > 1 && el("editor").hidden &&
            el("status").textContent === "本地工作区");
        await step("first");
        const first = () => preview("先预览 #+% 1", "取消此文件");
        await wait("first forwarded preview", first);
        const panel = el("launchDialog");
        await step("queued");
        check(first() && panel === el("launchDialog") && el("editor").hidden,
            "queued request replaced or imported the active preview");
        el("launchCancel").click();
        await wait("queued preview after cancellation", () => !panel.isConnected &&
            preview("转发样本", "转发目标"));
        check(el("editor").hidden && el("launchBook").value, "unexpected automatic import");
        await step("review");
        el("launchImport").click();
        await wait("confirmed native import", native);

        el("new").click();
        await wait("second note", () => !el("editor").inert && !el("body").readOnly &&
            !el("body").hidden && el("title").value === "");
        input("title","保留中的笔记");
        input("body","再次启动应保留当前笔记");
        document.dispatchEvent(new KeyboardEvent("keydown", {key:"s", ctrlKey:true, bubbles:true}));
        await wait("saved baseline", () => el("items").textContent.includes("再次启动应保留当前笔记"));
        el("body").focus();
        el("body").setSelectionRange(1,4);
        await step("empty");
        check(!el("launchDialog") && el("title").value === "保留中的笔记" &&
            el("body").value === "再次启动应保留当前笔记" &&
            el("body").selectionStart === 1 && el("body").selectionEnd === 4,
            "empty launch discarded the active note or selection");

        // Keep typing until navigation starts so a normal autosave cannot
        // mask lost changes in the deep-link transition on a busy runner.
        const draft = "链接跳转前的草稿 🌱";
        input("body",draft);
        check(el("status").textContent === "尚未保存", "draft was not dirty");
        const typing = setInterval(() => {
            if (!el("editor").inert && el("status").textContent === "尚未保存" &&
                el("title").value === "保留中的笔记" && el("body").value === draft) {
                el("body").dispatchEvent(new Event("input",{bubbles:true}));
            }
        }, 100);
        try {
            await step("link");
            await wait("forwarded block link", native);
        } finally {
            clearInterval(typing);
        }
        await step("saved");
        const original = [...el("items").querySelectorAll("button")]
            .find(button => button.textContent.includes("保留中的笔记"));
        check(original, "draft missing from notebook");
        original.click();
        await wait("reopen saved draft", () => !el("editor").inert &&
            el("title").value === "保留中的笔记" && el("body").value === draft);
        // Leave a detached editor alive. The next activation must rebuild a
        // main window from the original config and consume the queued link.
        const {id} = (await list()).find(row => row.title === "保留中的笔记");
        await window.__TAURI__.core.invoke("open_note", {id});
        await window.__TAURI__.window.getCurrentWindow().destroy();
    } catch (error) {
        await finish(String(error));
    }
})();
