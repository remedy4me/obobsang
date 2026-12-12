// Disposable desktop fixture only. Tests real IPC, dialog navigation and reader scroll.
(async()=>{
    const el=id=>document.getElementById(id);
    const q=selector=>document.querySelector(selector);
    const finish=error=>window.__TAURI__.core.invoke("finish",{error});
    const ready=()=>el("assetReport")?.getAttribute("aria-busy")==="false" && !el("assetBrowse").hidden;
    const list=()=>el("assetMatches").children;
    const block=()=>q('#reader [data-block="20261027110000-par0099"]');
    function check(ok,label){
        if (!ok) throw Error([label,el("assetReportStatus")?.textContent,el("dialogError")?.textContent,
            el("message")?.textContent,el("status")?.textContent].join(" / "));
    }
    async function wait(label,test){
        for (let i=0;i<240;i++) {
            if (test()) return;
            await new Promise(resolve=>setTimeout(resolve,50));
        }
        check(false,label);
    }
    function filter(status){
        el("assetStatus").value=status;
        el("assetStatus").dispatchEvent(new Event("change"));
    }
    async function inspect(){
        el("resources").click();
        await wait("resources",()=>el("dialog").open && el("inspectAssets"));
        el("inspectAssets").click();
        await wait("report",ready);
    }
    try {
        await wait("bootstrap",()=>el("book").options.length>1 && el("status").innerText!=="正在读取…");
        el("workspace").click();
        el("name").value=window.testAssetCleanup;
        el("confirm").click();
        await wait("import",()=>!el("dialog").open && !el("editor").inert && block());
        await inspect();
        filter("referenced");
        check(list().length===1 && !q("#assetMatches input") && list()[0].dataset.path==="assets/used.txt","used asset");
        filter("unused");
        check(list().length===1 && el("assetReview").disabled,"unused list");
        q("#assetMatches input").click();
        el("assetReview").click();
        check(!el("assetDecision").hidden && el("assetSelected").textContent==="assets/loose.txt","review");
        el("assetCancel").click();
        check(el("assetDecision").hidden && q("#assetMatches input").checked,"cancel");
        el("assetReview").click();
        el("assetConfirm").click();
        el("assetConfirm").click();
        await wait("moved",()=>ready() && !list().length && el("assetReportStatus").textContent.includes("已移入"));
        el("assetReportClose").click();
        await wait("refresh reader",()=>!el("assetReport") && !el("dialog").open && !el("editor").inert);
        await inspect();
        check(!el("versions").textContent.includes("assets/loose.txt"),"archived resource still visible");
        filter("archived");
        check(list().length===1,"archive persistence");
        el("assetSelectPage").click();
        el("assetReview").click();
        check(!el("assetDecision").hidden && el("assetConfirm").textContent==="确认恢复","restore review");
        el("assetConfirm").click();
        await wait("restored",()=>ready() && !list().length && el("assetReportStatus").textContent.includes("已恢复"));
        filter("unused");
        check(list().length===1 && list()[0].dataset.path==="assets/loose.txt","restored path");
        filter("missing");
        check(list().length===1 && list()[0].dataset.path==="assets/missing item.pdf","missing");
        q('#assetMatches button[data-block="20261027110000-par0099"]').click();
        await wait("scroll to missing block",()=>!el("dialog").open && !el("assetReport") && !el("editor").inert &&
            block() && block().getBoundingClientRect().top<innerHeight && block().getBoundingClientRect().bottom>0);
        await finish("");
    } catch (error) { await finish(String(error)+" "+error.stack); }
})();
