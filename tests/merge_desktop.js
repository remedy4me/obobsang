// Smoke builds only. Each run creates a fresh, local, disposable secret.
(async () => {
    const fixture = JSON.parse(window.testMergeJSON);
    delete window.testMergeJSON;
    const el = id => document.getElementById(id);
    const get = name => el("merge" + name);
    const verify = (ok, label) => { if (!ok) throw Error(label); };
    const wait = async (label, ready) => {
        for (let i = 0; i < 500; ++i) {
            if (ready()) return;
            await new Promise(resolve => setTimeout(resolve, 50));
        }
        throw Error(label);
    };
    async function settled(label, failure = false) {
        await wait(label, () => get("Dialog").getAttribute("aria-busy") === "false");
        const err = get("Error").textContent;
        verify(!get("Key").value && !get("Dialog").textContent.includes(fixture.key), "secret not cleared");
        if (failure) verify(err && get("Review").hidden, label);
        else if (err) throw Error(label + " / " + err);
    }
    const change = (name, value) => {
        get(name).value = value;
        get(name).dispatchEvent(new Event(name === "Scope" ? "change" : "input"));
    };
    const rows = () => Array.from(get("Rows").querySelectorAll("article"));
    const finish = error => window.__TAURI__.core.invoke("finish", {error});
    try {
        await wait("startup", () => el("book").options.length > 1 && el("status").innerText !== "正在读取…");
        el("repository").click();
        await wait("repository capabilities", () => el("repoMerge") && !el("repoMerge").hidden);
        const secret = el("repoSecret");
        secret.value = fixture.key;
        el("repoMerge").click();
        await wait("open", () => get("Dialog")?.open && !el("repoDialog"));
        verify(!secret.value, "previous password");
        for (const name of ["Base","Local","Cloud"]) get(name).value = fixture[name.toLowerCase()];
        get("Key").value = "intentionally wrong";
        get("Inspect").click();
        await settled("wrong passphrase", true);
        for (let run = 0; run < 2; ++run) {
            get("Key").value = fixture.key;
            get("Inspect").click();
            await settled("review");
            verify(!get("Review").hidden && get("Apply").disabled && rows().length === 2, "two conflicts");
            get("Trust").click();
            verify(get("Apply").disabled, "empty choices");
            const note = rows().find(item => item.dataset.path.endsWith("note.txt"));
            note.querySelector(".mergeCompare").click();
            await settled("compare note");
            const texts = note.querySelector(".mergeText");
            verify(texts.textContent.includes("common version") && texts.textContent.includes("<b>cloud</b>") &&
                texts.textContent.includes("<b>local</b>") && texts.querySelector("mark") &&
                !texts.querySelector("b"), "text safety and highlights");
            note.querySelector("input[value=cloud]").click();
            verify(!get("Trust").checked && get("Apply").disabled, "confirm again after changes");
            if (!run) {
                get("Back").click();
                verify(get("Review").hidden && !get("Key").value && !rows().length, "discard choices");
                continue;
            }
        }
        change("Scope","todo");
        verify(rows().length === 1 && rows()[0].dataset.path.endsWith(".sy"), "remaining sy");
        const doc = rows()[0];
        doc.querySelector(".mergeCompare").click();
        await settled("compare document");
        verify(["初始正文","local 文档内容","cloud 文档内容"].every(text =>
            doc.querySelector(".mergeText").textContent.includes(text)), "sy content");
        doc.querySelector("input[value=local]").click();
        verify(!rows().length && get("Apply").disabled, "todo complete");
        change("Scope","all");
        verify(rows().length === 20 && get("Prev").disabled, "first page");
        get("Next").click();
        verify(rows().length === 4 && get("Next").disabled, "last page");
        change("Search","NOTE.TXT");
        verify(rows().length === 1 && rows()[0].querySelector("input[value=cloud]").checked, "preserved choice");
        get("Trust").click();
        verify(!get("Apply").disabled, "ready to apply");
        get("Apply").click();
        await settled("apply");
        verify(!get("Done").hidden && get("Output").value.startsWith("/") && !rows().length, "new output");
        get("Close").click();
        await wait("close", () => !get("Dialog"));
        await finish("");
    } catch (error) {
        await finish(String(error.message || error) + " / " + (error.stack || ""));
    }
})();
