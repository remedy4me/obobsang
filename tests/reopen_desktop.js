// Isolated smoke binary only. Every phase is a fresh process.
(async()=>{
    const el=id=>document.getElementById(id), mode=window.reopenScenario;
    const finish=error=>window.__TAURI__.core.invoke("finish",{error});
    const pause=ms=>new Promise(resolve=>setTimeout(resolve,ms));
    function check(value,label) {
        if (!value) throw Error([mode,label,el("message")?.textContent,el("spaceStartupNotice")?.textContent,
            el("spaceError")?.textContent,el("dialogError")?.textContent].join(" / "));
    }
    async function wait(label,test) {
        for (let i=0;i<300;i++) {
            if (test()) return;
            await pause(50);
        }
        check(false,label);
    }
    function type(id,value) {
        el(id).value=value;
        el(id).dispatchEvent(new Event("input",{bubbles:true}));
    }
    async function settings(remember,enabled) {
        el("switchSpace").click();
        await wait("open settings",()=>el("spaceDialog")?.open && !el("spaceStartup").hidden);
        check(el("spaceRemember").checked===remember && el("spaceResume").checked===enabled,"initial flags");
        el("spaceRemember").click();
        if (remember && !enabled) el("spaceRemember").click();
        el("spaceResume").click();
        el("spaceStartupSave").click();
        await wait("save settings",()=>!el("spaceDialog"));
    }
    const ready=()=>el("book").options.length>1 && !el("editor").inert;
    const treeRow=()=>document.querySelector('#items .tree button[title="继续阅读"]');
    try {
        await wait("startup",ready);
        const {current,offer}=await window.__TAURI__.core.invoke("dispatch",{action:{op:"space_context"}});
        if (mode==="default") {
            el("new").click();
            await wait("new note",()=>ready()&&!el("editor").hidden);
            type("title","私密标题");
            type("body","仅保存在数据库中的正文\n".repeat(200));
            await settings(false,false);
            el("body").scrollTop=440;
            check(el("body").scrollTop>400,"body scroll");
            await pause(850);
        } else if (mode==="linked") {
            await wait("explicit import offer",()=>el("dialog").open && offer && el("name").value===offer);
            el("confirm").click();
            await wait("tree",()=>!el("dialog").open && ready() && treeRow());
            treeRow().click();
            await wait("second",()=>ready() && treeRow()?.getAttribute("aria-current")==="true" &&
                el("title").value==="继续阅读");
            await settings(true,false);
            el("reader").scrollTop=620;
            check(el("reader").scrollTop>600,"reader scroll");
            await pause(850);
        } else if (mode==="auto") {
            check(current.linked&&!offer,"offline copy");
            await wait("restored selected notebook, note and scroll",()=>!el("dialog").open && ready() &&
                treeRow()?.getAttribute("aria-current")==="true" && el("book").value &&
                el("title").value==="继续阅读" && Math.abs(el("reader").scrollTop-620)<4);
        } else if (mode==="file") {
            await wait("file preview",()=>el("launchDialog")?.open && el("launchHeading").textContent==="先预览");
            check(current.id==="default" && el("body").scrollTop===0,"file lost priority");
            el("launchCancel").click();
            await wait("cancel file",()=>!el("launchDialog"));
        } else if (mode==="link") {
            await wait("deep link",()=>ready() && el("title").value==="定位目标" &&
                el("reader").textContent.includes("跨库隔离成功"));
            check(current.linked && !el("dialog").open,"target workspace");
        } else if (mode==="override" || mode==="reset") {
            await wait("restored plain position",()=>current.id==="default" && el("title").value==="私密标题" &&
                Math.abs(el("body").scrollTop-440)<4);
            if (mode==="reset") await settings(true,true);
        } else if (mode==="disabled") {
            await wait("opt out",()=>current.id==="default" && el("title").value==="私密标题" &&
                el("body").scrollTop===0);
        } else if (mode==="fallback") {
            await wait("missing workspace warning",()=>current.id==="default" &&
                el("message").textContent.includes("不可用") && el("title").value==="私密标题");
        } else check(false,"unknown scenario");
        await finish("");
    } catch (error) {await finish(String(error)+" "+error.stack);}
})();
