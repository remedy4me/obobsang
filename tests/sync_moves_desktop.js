// Injected only in the smoke profile, with a Rust-owned temporary directory.
(async()=>{
    const el=id=>document.getElementById(id);
    const finish=error=>window.__TAURI__.core.invoke("finish",{error});
    const check=(condition,what)=>{if(!condition)throw Error(what);};
    const idle=()=>el("localSyncDialog")?.getAttribute("aria-busy")==="false";
    const row=(kind,suffix)=>el("localSyncChanges").querySelector(
        '.sync-change[data-kind="'+kind+'"][data-path$="'+suffix+'.sy"]');
    async function wait(what,test){
        for(let i=0;i<300;i++){
            if(test())return;
            await new Promise(resolve=>setTimeout(resolve,50));
        }
        throw Error([what,el("status")?.innerText,el("localSyncError")?.innerText,
            el("localSyncStatus")?.textContent].join(" / "));
    }
    const input=(id,text)=>{
        el(id).value=text;
        el(id).dispatchEvent(new Event("input"));
    };
    async function preview(){
        el("localSync").click();
        await wait("dialog",()=>el("localSyncDialog")?.open);
        input("localSyncPath",window.testLocalSync);
        el("localSyncPreview").click();
        await wait("scan",idle);
        check(!el("localSyncError").textContent,"invalid preview");
    }
    async function close(){
        el("localSyncClose").click();
        await wait("close",()=>!el("localSyncDialog"));
    }
    try{
        await wait("start",()=>el("book")?.options.length>1 && el("status").innerText!=="正在读取…");
        el("workspace").click();
        await wait("import dialog",()=>el("dialog").open);
        input("name",window.testLocalSync);
        el("confirm").click();
        await wait("import",()=>!el("dialog").open && !el("editor").inert &&
            !el("localSync").hidden && el("items").textContent.includes("同步样本更新"));
        await window.__TAURI__.core.invoke("change_sync_fixture");
        await preview();
        const move=row("moved","sync002").querySelector("input");
        const first=row("missing","sync001").querySelector("input");
        const skip=row("missing","sync004").querySelector("input");
        check(!move.checked && !first.checked && !skip.checked && el("localSyncApply").disabled,"defaults");
        row("moved","sync002").querySelector(".sync-compare").click();
        await wait("compare",()=>idle() && !el("localSyncCompare").hidden);
        check(el("localSyncSourceTitle").textContent==="已移动并改名" &&
            el("localSyncLocalBody").textContent.includes("更新原始正文"),"wrong move diff");
        el("localSyncCompareClose").click();
        move.click();
        first.click();
        el("localSyncApply").click();
        const consent=()=>el("localSyncReplacements").querySelector("input");
        check(consent() && !consent().checked && el("localSyncReplacements").children.length===2,"review");
        el("localSyncAcknowledge").click();
        check(el("localSyncConfirm").disabled,"missing individual confirmation");
        consent().click();
        check(!el("localSyncConfirm").disabled,"individual consent");
        el("localSyncBack").click();
        el("localSyncApply").click();
        check(!consent().checked && !el("localSyncAcknowledge").checked,"reused consent");
        consent().click();
        el("localSyncAcknowledge").click();
        el("localSyncConfirm").click();
        await wait("moved",()=>idle() && el("localSyncStatus").textContent.includes("已应用 2 项变化"));
        await close();
        await wait("refresh",()=>el("items").textContent.includes("已移动并改名") &&
            !el("items").textContent.includes("同步样本冲突") && !el("editor").inert);
        el("trash").click();
        await wait("trash",()=>el("title").value==="同步样本冲突" && el("remove").textContent==="恢复笔记" && !el("editor").inert);
        el("remove").click();
        await wait("restore",()=>el("editor").hidden && !el("editor").inert);
        el("trash").click();
        await wait("tree",()=>!el("localSync").hidden && el("items").textContent.includes("同步样本冲突") && !el("editor").inert);
        await preview();
        check(!row("moved","sync002") && !row("missing","sync001").querySelector("input") &&
            !row("missing","sync004").querySelector("input").checked,"restore or repeat");
        await finish("");
    }catch(e){await finish(String(e));}
})();
