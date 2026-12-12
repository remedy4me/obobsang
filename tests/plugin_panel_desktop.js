// Smoke-only, invoked for our synthetic fixture in a temporary profile.
(async()=>{
    const q=selector=>document.querySelector(selector);
    const finish=error=>window.__TAURI__.core.invoke("finish",{error});
    const ready=()=>q('#pluginsDialog[open][aria-busy="false"]');
    const check=(ok,msg)=>{if(!ok)throw Error(msg);};
    const shown=kind=>q('#pluginPanel[aria-busy="false"][data-kind="'+kind+'"]');
    async function wait(label,test){
        for(let i=0;i<240;i++){
            if(test())return;
            await new Promise(resolve=>setTimeout(resolve,50));
        }
        throw Error([label,q("#pluginError")?.textContent,q("#pluginPanel")?.textContent].join(" / "));
    }
    async function open(role,kind){
        q('#pluginEntries [data-role="'+role+'"]').click();
        await wait(role,()=>shown(kind));
    }
    async function draft(){
        const action=q('.plugin-panel-action[data-role=button]');
        action.click();
        action.click();
        await wait("draft",()=>q('#pluginPanel[aria-busy=false] .plugin-panel-grant'));
        const note=q(".plugin-panel-grant").textContent;
        check(note.includes("reading.json") && note.includes("新增"),"missing change summary");
        check(q(".plugin-panel-message").textContent==="已阅读 1 次","double activation");
    }
    try{
        const resume=window.panelFixture==="resume";
        await wait("bootstrap",()=>q("#book")?.options.length>1 && q("#status").innerText!=="正在读取…");
        check(!q("#pluginEntries"),"a previous grant survived restart");
        q("#plugins").click();
        await wait("plugins",ready);
        if(!resume){
            q("#pluginPath").value=window.panelFixture;
            q("#pluginInstall").click();
            await wait("installed",()=>ready() && q(".plugin-panel-load")?.disabled);
            q(".plugin-toggle").click();
            await wait("enabled",()=>ready() && !q(".plugin-panel-load").disabled);
        }
        q(".plugin-panel-load").click();
        check(q(".plugin-confirm").textContent==="授权加载","missing grant");
        q(".plugin-cancel").click();
        check(!q("#pluginEntries"),"automatic registration");
        q(".plugin-panel-load").click();
        q(".plugin-confirm").click();
        await wait("registered",()=>ready() && q('#pluginEntries[aria-busy=false] .plugin-entry'));
        q("#pluginsClose").click();
        await wait("closed",()=>!q("#pluginsDialog"));
        if(resume){
            await open("dock","dock");
            check(shown("dock").textContent.includes("已阅读 1 次"),"persistence");
            q("#plugins").click();
            await wait("manage again",ready);
            q(".plugin-toggle").click();
            await wait("disabled",()=>ready() && q(".plugin-panel-load")?.disabled && !q("#pluginEntries") && !q("#pluginPanel"));
        }else{
            await open("top","menu");
            check(q(".plugin-panel-action:disabled").textContent==="减去一次","disabled nested item");
            q(".plugin-panel-action").click();
            await wait("custom tab",()=>shown("tab"));
            check(shown("tab").textContent.includes("已阅读 0 次"),"first read");
            await draft();
            q(".plugin-panel-reject").click();
            await open("dock","dock");
            check(shown("dock").textContent.includes("已阅读 0 次"),"cancel persisted");
            await draft();
            const save=q(".plugin-panel-apply");
            save.click();
            save.click();
            await wait("commit",()=>q("#pluginEntries[aria-busy=false] .plugin-entry-reload"));
            q(".plugin-entry-reload").click();
            await wait("refresh",()=>q("#pluginEntries[aria-busy=false] .plugin-entry"));
            await open("context","menu");
            const reset=q(".plugin-panel-action");
            check(reset.textContent==="清空计数" && !reset.disabled,"stale state");
            reset.click();
            await wait("reset preview",()=>q("#pluginPanel[aria-busy=false] .plugin-panel-grant")?.textContent.includes("删除"));
            q(".plugin-panel-close").click();
            q(".plugin-entry-clear").click();
            check(!q("#pluginPanel") && !q("#pluginEntries"),"detach");
        }
        await finish("");
    }catch(error){await finish(String(error));}
})();
