// Smoke builds only. Use a new isolated profile and synthetic loopback bucket.
(async () => {
    const cfg = JSON.parse(window.automaticJSON);
    delete window.automaticJSON;
    const el = id => document.getElementById(id);
    const auto = name => el("auto" + name);
    const verify = (ok, label) => {if (!ok) throw Error(label);};
    const wait = async (label, ready) => {
        for (let i = 0; i < 700; ++i) {
            if (ready()) return;
            if (auto("Error")?.textContent) throw Error(label + " " + auto("Error").textContent);
            await new Promise(resolve => setTimeout(resolve, 50));
        }
        throw Error(label + " " + (auto("Dialog")?.dataset.phase || ""));
    };
    const phase = p => wait(p, () => auto("Dialog")?.dataset.phase === p);
    const invoke = window.__TAURI__.core.invoke;
    const act = action => invoke("dispatch", {action});
    async function open() {
        el("repository").click();
        await wait("repository dialog", () => el("repoAutomatic") && !el("repoAutomatic").hidden);
        el("repoAutomatic").click();
        await wait("backup dialog", () => auto("Dialog")?.open && !el("repoDialog"));
    }
    try {
        await wait("startup", () => el("book").options.length > 1 && el("status").innerText !== "正在读取…");
        el("book").selectedIndex = 1;
        const book = Number(el("book").value);
        const create = title => act({op:"create",book,draft:{title,body:"backup smoke " + title}});
        await create("first");
        await open();
        await phase("stopped");
        verify(!auto("Preview").disabled, "scope");
        auto("Provider").value = "s3";
        auto("Provider").dispatchEvent(new Event("change"));
        const values = {Endpoint:"endpoint",Region:"region",Bucket:"bucket",AccessKey:"access_key",Password:"secret_key",
            SessionToken:"session_token",Key:"key",Repeat:"key"};
        for (const [name, key] of Object.entries(values)) auto(name).value = cfg[key];
        auto("Preview").click();
        await phase("review");
        verify(auto("Confirm").disabled, "confirmation mandatory");
        verify(auto("Review").textContent.includes(cfg.endpoint) && auto("Review").textContent.includes("空仓库"),"destination");
        for (const name of ["AccessKey","Password","SessionToken","Key","Repeat"]) {
            const node = auto(name);
            verify(node.type === "password" && node.autocomplete === "off" && !node.value, "credential field");
            verify(!auto("Dialog").textContent.includes(cfg[values[name]]), "credential leak");
        }
        auto("Consent").click();
        auto("Confirm").click();
        await phase("waiting");
        auto("Pause").click();
        await phase("paused");
        auto("Close").click();
        await wait("closed", () => !auto("Dialog"));
        await create("second");
        await open();
        await phase("paused");
        auto("Resume").click();
        await wait("incremental", () => auto("Dialog").dataset.phase === "waiting" && auto("Review").textContent.includes("已发布 2 次"));
        auto("Stop").click();
        await phase("stopped");
        verify(auto("Review").textContent.includes("加密基线"),"retained base");
        auto("Close").click();
        await wait("closed", () => !auto("Dialog"));
        await invoke("finish", {error:""});
    } catch (e) {
        await invoke("finish", {error:String(e.message || e) + " " + (e.stack || "")});
    }
})();
