// Isolated smoke profile. The peer runs against the same loopback bucket.
(async () => {
    const cfg = JSON.parse(window.updatesJSON);
    delete window.updatesJSON;
    const el = id => document.getElementById(id);
    const auto = name => el("auto" + name);
    const invoke = window.__TAURI__.core.invoke;
    const act = action => invoke("dispatch", {action});
    const verify = (ok, label) => {if (!ok) throw Error(label);};
    async function wait(label, condition) {
        for (let n = 0; n < 700; n++) {
            if (await condition()) return;
            const err = el("mergeError")?.textContent || auto("Error")?.textContent;
            if (err) throw Error(label + " " + err);
            await new Promise(resolve => setTimeout(resolve, 50));
        }
        throw Error(label);
    }
    const phase = p => wait(p, () => auto("Dialog")?.dataset.phase === p);
    async function open(mode) {
        el("repository").click();
        await wait(mode, () => el(mode) && !el(mode).hidden);
        el(mode).click();
        await phase("stopped");
        auto("Provider").value = "s3";
        auto("Provider").dispatchEvent(new Event("change"));
        const values = {Endpoint:"endpoint",Region:"region",Bucket:"bucket",AccessKey:"access_key",Password:"secret_key",
            SessionToken:"session_token",Key:"key",Repeat:"key"};
        for (const [name,key] of Object.entries(values)) auto(name).value = cfg[key];
    }
    try {
        await wait("startup", () => el("book").options.length > 1 && el("status").innerText !== "正在读取…");
        el("workspace").click();
        await wait("workspace", () => el("dialog").open);
        el("name").value = cfg.source;
        el("confirm").click();
        await wait("import", () => !el("editor").inert && !el("dialog").open && Number(el("book").value) > 1);
        const book = Number(el("book").value);
        await open("repoAutomatic");
        auto("Preview").click();
        await phase("review");
        auto("Consent").click();
        auto("Confirm").click();
        await phase("waiting");
        auto("Stop").click();
        await phase("stopped");
        const base = await act({op:"auto_backup",request:{kind:"status"}});
        verify(base.base && base.publications === 1,"baseline");
        auto("Close").click();
        await wait("close", () => !auto("Dialog"));
        const [{id}] = await act({op:"tree",book});
        await act({op:"edit",id,revision:1,edits:[{kind:"text",path:[0,0],text:"my local version"}]});
        const {source,key,...connection} = cfg;
        await wait("remote", async () => {
            try {
                const head = await act({op:"transfer",request:{kind:"head",site:{provider:"s3",...connection}}});
                return head.catalog_current && head.sequence_current && head.latest !== base.latest;
            } catch {return false;}
        });
        await open("repoUpdates");
        auto("Base").value = base.base;
        auto("Preview").click();
        await wait("conflict", () => el("mergeDialog")?.open && el("mergeRows")?.querySelector('input[value="cloud"]'));
        verify(el("mergeApply").disabled, "no implicit conflict choice");
        const row = el("mergeRows").querySelector("article");
        row.querySelector(".mergeCompare").click();
        await wait("comparison", () => row.textContent.includes("my local version") && row.textContent.includes("remote version"));
        row.querySelector('input[value="cloud"]').click();
        el("mergeTrust").click();
        el("mergeApply").click();
        await wait("prepare", () => el("updateStage") && !el("updateStage").hidden);
        verify(!el("updateReason").textContent && el("updateApply").disabled, "write consent");
        el("updateTrust").click();
        el("updateApply").click();
        await wait("applied", () => !el("updateDone").hidden);
        verify((await act({op:"get",id})).body === "remote version", "body after apply");
        verify(el("updateUndo").disabled, "undo consent");
        el("updateUndoTrust").click();
        el("updateUndo").click();
        await wait("undo", () => el("updateMessage").textContent.includes("已撤销"));
        verify((await act({op:"get",id})).body === "my local version", "undo body");
        el("mergeClose").click();
        await wait("refresh", () => !el("mergeDialog") && el("reader").innerText.includes("my local version"));
        await invoke("finish",{error:""});
    } catch (err) {
        await invoke("finish",{error:String(err.message || err) + " " + (err.stack || "")});
    }
})();
