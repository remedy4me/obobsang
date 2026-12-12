// Disposable desktop fixture only. Tests real IPC, dialog navigation and global link updates.
(async()=>{
    const el=id=>document.getElementById(id);
    const q=selector=>document.querySelector(selector);
    const finish=error=>window.__TAURI__.core.invoke("finish",{error});
    const ready=()=>el("assetReport")?.getAttribute("aria-busy")==="false" && !el("assetBrowse").hidden;
    const list=()=>el("assetMatches").children;
    const block=()=>q('#reader [data-block="20261027110000-par0001"]');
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
        el("name").value=window.testResourceOps;
        el("confirm").click();
        await wait("import",()=>!el("dialog").open && !el("editor").inert && block());
        await inspect();
        const click=id=>el(id).click();
        const idle=()=>!el("assetReport").inert;
        const review=()=>idle() && !el("assetPlan").hidden;
        const rename=q("#assetMatches .assetRename");
        check(rename,"rename control");
        rename.click();
        el("assetStem").value="../bad";
        click("assetPreview");
        await wait("reject path",()=>idle() && el("assetReportStatus").textContent.includes("名称"));
        el("assetStem").value="归档";
        click("assetPreview");
        await wait("preview rename",review);
        check(el("assetSummary").textContent.includes("2 处") && el("assetImpacts").children.length===1,"impact");
        click("assetBack");
        click("assetBack");
        check(ready() && list().length===2,"cancel");
        rename.click();
        el("assetStem").value="归档";
        click("assetPreview");
        await wait("second preview",review);
        const newPath=el("assetNew").textContent;
        check(newPath.startsWith("assets/归档-") && newPath.endsWith(".txt"),"new native path");
        click("assetApply");
        click("assetApply");
        await wait("updated",()=>ready() && Array.from(list()).some(r=>r.dataset.path===newPath));
        click("assetDuplicates");
        await wait("group",()=>idle() && !el("assetOrganizer").hidden && el("assetFrom").options.length===2);
        function choose(id,key){
            const select=el(id);
            select.selectedIndex=Array.from(select.options).findIndex(o=>o.textContent.includes(key));
            check(select.selectedIndex>=0,id);
        }
        choose("assetFrom",newPath);
        choose("assetTo","keep-");
        click("assetPreview");
        await wait("reuse preview",review);
        check(el("assetNew").textContent.includes("keep-") && el("assetOld").textContent===newPath,"explicit target");
        click("assetApply");
        await wait("reused",()=>ready() && list().length===1 && list()[0].dataset.path.includes("keep-"));
        filter("retained");
        check(list().length===2 && !q("#assetMatches .assetRename"),"retained");
        click("assetReportClose");
        await wait("reader",()=>!el("assetReport") && !el("dialog").open && !el("editor").inert && block()?.textContent.includes("keep-"));
        await finish("");
    } catch(error){await finish(String(error)+" "+error.stack);}
})();
