// Smoke only. Never install packages from the actual user profile.
(async()=>{
    const q=selector=>document.querySelector(selector);
    const finish=error=>window.__TAURI__.core.invoke("finish",{error});
    const ready=()=>q('#pluginsDialog[open][aria-busy="false"]');
    const check=(ok,msg)=>{if(!ok)throw Error(msg);};
    const click=selector=>q(selector).click();
    const usage=n=>q(".plugin-usage")?.textContent.includes("· "+n+" 项");
    const version=n=>q(".plugin-meta")?.textContent.includes(" · "+n+" · ");
    async function wait(label,test){
        for(let i=0;i<240;i++){
            if(test())return;
            await new Promise(resolve=>setTimeout(resolve,50));
        }
        throw Error([label,q("#pluginError")?.textContent,q("#pluginStatus")?.textContent].join(" / "));
    }
    function path(id){
        q("#pluginPath").value=window.packageFixture+"/"+id+".zip";
        q("#pluginPath").dispatchEvent(new Event("input",{bubbles:true}));
    }
    async function review(id,button="#pluginInstall"){
        path(id);
        click(button);
        await wait("review "+id,()=>ready() && q("#pluginReview"));
        const box=q("#pluginReview");
        check(box.textContent.includes("ZIP SHA-256") && !box.querySelector("b"),"untrusted metadata");
        return box;
    }
    async function toggle(enabled){
        click(".plugin-toggle");
        await wait("toggle",()=>ready() && q(".plugin-load").disabled!==enabled);
    }
    async function command(version,count){
        click(".plugin-load");
        await wait("commands",()=>ready() && q(".plugin-command")?.textContent==="计数");
        click(".plugin-command");
        await wait("run",()=>ready() && usage(1) && q(".plugin-messages").textContent==="v"+version+" / "+count);
    }
    try{
        await wait("bootstrap",()=>q("#book")?.options.length>1 && q("#status").innerText!=="正在读取…");
        click("#plugins");
        await wait("plugins",ready);
        if(window.packageFixture==="resume"){
            check(version(2) && usage(1) && q(".plugin-load").disabled,"restart");
            await toggle(true);
            await command(2,2);
            click(".plugin-rollback");
            click(".plugin-cancel");
            check(version(2) && !q(".plugin-load").disabled,"rollback was not cancelled");
            click(".plugin-rollback");
            click(".plugin-confirm");
            await wait("rollback",()=>ready() && version(1) && q(".plugin-load").disabled);
            check(usage(1) && q(".plugin-rollback"),"reversible code-only rollback");
            await toggle(true);
            await command(1,3);
            await toggle(false);
            click(".plugin-remove");
            check(q(".plugin-confirmation").textContent.includes("回退副本"),"removal disclosure");
            click(".plugin-confirm");
            await wait("remove",()=>ready() && !q(".plugin-card"));
        }else{
            await review("1");
            check(!q(".plugin-card"),"premature install");
            click("#pluginReviewCancel");
            await review("1","#pluginInspect");
            path("2");
            check(!q("#pluginReview"),"old path approval");
            await review("1");
            click("#pluginReviewApply");
            await wait("installed",()=>ready() && version(1) && q(".plugin-load").disabled && usage(0));
            await toggle(true);
            await command(1,1);
            await review("1");
            check(!q("#pluginReviewApply"),"duplicate replacement");
            click("#pluginReviewCancel");
            path("bad");
            click("#pluginInstall");
            await wait("bad archive",()=>ready() && q("#pluginError").textContent);
            check(version(1) && usage(1) && q("#pluginPath").value.endsWith("/bad.zip"),"recovery");
            const box=await review("2");
            check(box.textContent.includes("署名发生变化") && box.textContent.includes("保留现有 1 项"),"impact");
            click("#pluginReviewCancel");
            check(version(1) && !q(".plugin-load").disabled,"cancelled replacement");
            await review("2");
            const apply=q("#pluginReviewApply");
            apply.click();
            apply.click();
            await wait("updated",()=>ready() && version(2) && q(".plugin-load").disabled && q(".plugin-rollback"));
            check(usage(1) && !q(".plugin-meta b") && !q(".plugin-command"),"preservation");
        }
        await finish("");
    }catch(error){await finish(String(error));}
})();
