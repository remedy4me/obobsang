// Injected by the smoke build into a fresh synthetic profile only.
(async()=>{
    const q=selector=>document.querySelector(selector);
    const finish=error=>window.__TAURI__.core.invoke("finish",{error});
    const ready=()=>q('#pluginsDialog[open][aria-busy="false"]');
    const check=(ok,msg)=>{if(!ok)throw Error(msg);};
    async function wait(label,predicate){
        for(let i=0;i<240;i++){
            if(predicate())return;
            await new Promise(resolve=>setTimeout(resolve,50));
        }
        throw Error([label,q("#pluginError")?.textContent,q("#pluginSettings [role=alert]")?.textContent].join(" / "));
    }
    try {
        await wait("bootstrap",()=>q("#book")?.options.length>1 && q("#status").innerText!=="正在读取…");
        q("#plugins").click();
        await wait("plugins",ready);
        q("#pluginPath").value=window.settingsFixture;
        q("#pluginInstall").click();
        await wait("installed",()=>ready() && q(".plugin-settings")?.disabled);
        q(".plugin-toggle").click();
        await wait("enabled",()=>ready() && !q(".plugin-settings").disabled);
        const open=async()=>{
            q(".plugin-settings").click();
            await wait("loaded",()=>ready() && q("#pluginSettings[open] textarea"));
            check(q("#pluginSettings strong").textContent==="称呼","translation");
            return q("#pluginSettings input");
        };
        const first=await open();
        check(first.value==="朋友","default name");
        first.value="cancelled";
        q(".plugin-settings-cancel").click();
        await wait("cancel",()=>!q("#pluginSettings"));
        const name=await open();
        check(name.value==="朋友","cancelled data retained");
        name.value="<b>A</b>";
        q("#pluginSettings input[type=checkbox]").click();
        q("#pluginSettings select").value="welcome";
        q("#pluginSettings textarea").value="甲\n乙";
        q(".plugin-settings-save").click();
        await wait("save",()=>!q("#pluginSettings") && q(".plugin-usage").textContent.includes("1 项"));
        q(".plugin-load").click();
        await wait("commands",()=>ready() && q(".plugin-command")?.textContent==="显示问候");
        q(".plugin-command").click();
        await wait("run",()=>ready() && q(".plugin-messages").textContent==="欢迎，<b>A</b> 🌷\n甲\n乙");
        check(!q(".plugin-messages b"),"interpreted HTML");
        check((await open()).value==="<b>A</b>","reopen settings");
        await finish("");
    } catch(e) {await finish(String(e));}
})();
