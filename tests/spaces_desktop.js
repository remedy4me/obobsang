// Exercised only by the smoke build and tests/spaces_desktop.py.
(async () => {
    const el = id => document.getElementById(id);
    const invoke = (command, args) => window.__TAURI__.core.invoke(command,args);
    const state = () => invoke("dispatch",{action:{op:"space_context"}});
    const mode = window.spaceScenario;
    const fail = label => {
        throw Error([mode,label,el("message")?.innerText,el("spaceError")?.innerText,
            el("dialogError")?.innerText,el("launchError")?.innerText].filter(Boolean).join(" / "));
    };
    async function wait(label,test) {
        for (let i=0; i<400; i++) {
            if (test()) return;
            await new Promise(resolve => setTimeout(resolve,50));
        }
        fail(label);
    }
    const set = (id,value) => {
        el(id).value = value;
        el(id).dispatchEvent(new Event("input",{bubbles:true}));
    };
    const menu = async () => {
        el("switchSpace").click();
        await wait("switcher",()=>el("spaceDialog")?.open && el("spaceEntries").children.length);
    };
    const close = async () => {
        el("spaceClose").click();
        await wait("dismiss switcher",()=>!el("spaceDialog"));
    };
    const imported = () => Array.from(el("book").options).some(o=>o.textContent==="独立源");
    try {
        await wait("ready",()=>el("switchSpace").onclick && el("book").options.length>1 && !el("editor").inert);
        const {current,offer} = await state();
        if (mode==="cancel" || mode==="import") {
            await wait("first launch",()=>el("dialog").open && el("name").value===offer);
            if (imported() || !current.linked || !offer || el("switchSpace").firstElementChild.textContent!==current.name) fail("automatic import");
            el(mode==="cancel" ? "cancel" : "confirm").click();
            await wait("close import",()=>!el("dialog").open && !el("editor").inert);
            if (mode==="cancel") {
                if (imported()) fail("cancel wrote notes");
            } else {
                await wait("queued block after import",()=>imported() && el("title").value==="定位目标" &&
                    el("reader").innerText.includes("跨库隔离成功"));
                if ((await state()).offer) fail("repeat import");
            }
        } else if (mode==="reopen") {
            if (!imported() || offer || el("dialog").open) fail("unnecessary import");
            await menu();
            if (!el("spaceEntries").querySelector('[aria-current="true"]')?.disabled) fail("current entry enabled");
            await close();
        } else if (mode==="concurrent" && current.id==="default") {
            if (offer || imported() || el("dialog").open) fail("default initial state");
            el("new").click();
            await wait("default draft",()=>!el("editor").hidden && !el("editor").inert);
            set("title","默认草稿");
            set("body","仅保存在默认工作空间");
            await menu();
            set("spaceInput","   ");
            el("spaceOpen").click();
            await wait("invalid name",()=>el("spaceError").textContent);
            set("spaceInput","独立空间");
            el("spaceKind").value="path";
            el("spaceKind").dispatchEvent(new Event("change"));
            if (el("spaceInput").value) fail("mode drafts mixed");
            set("spaceInput","invalid-relative");
            el("spaceOpen").click();
            await wait("invalid path rejected",()=>!el("spaceDialog").inert && el("spaceError").textContent);
            el("spaceKind").value="name";
            el("spaceKind").dispatchEvent(new Event("change"));
            if (el("spaceInput").value!=="独立空间") fail("local name lost");
            el("spaceOpen").click();
            el("spaceOpen").click();
            await wait("named child ready",()=>!el("spaceDialog"));
            await menu();
            if (el("spaceEntries").children.length!==3) fail("duplicate registration");
            const linked = Array.from(el("spaceEntries").children).find(b=>b.dataset.space.length===64);
            if (!linked) fail("linked entry missing");
            linked.click();
            await wait("linked child ready",()=>!el("spaceDialog"));
            await invoke("instance_step",{step:"spaces"});
            if (el("title").value!=="默认草稿" || el("body").value!=="仅保存在默认工作空间" ||
                imported() || el("launchDialog")) fail("cross-space navigation");
        } else if (mode==="concurrent") {
            if (!!imported()!==current.linked || offer) fail("child state");
            const expected = current.linked ? "源空间接收" : "新空间接收";
            await wait("routed markdown",()=>el("launchDialog")?.open && el("launchImport"));
            if (el("launchHeading").textContent!==expected) fail("wrong destination");
            el("launchImport").click();
            await wait("routed note saved",()=>!el("launchDialog") && el("title").value===expected &&
                el("reader").innerText.includes(expected));
        } else fail("unexpected mode");
        await invoke("finish",{error:""});
    } catch (error) {
        await invoke("finish",{error:String(error)});
    }
})();
