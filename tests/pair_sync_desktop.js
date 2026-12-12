// Synthetic, loopback-only desktop test. Accelerate one timer tick. No extra
// IPC entry point or privileged bypass for confirming or applying a change.
(async()=>{
    const cfg=JSON.parse(window.pairJSON);
    delete window.pairJSON;
    const el=id=>document.getElementById(id);
    const pair=name=>el("pair"+name);
    const invoke=window.__TAURI__.core.invoke;
    const act=action=>invoke("dispatch",{action});
    const status=()=>act({op:"check_updates",request:{kind:"pair",request:{kind:"status"}}});
    const verify=(ok,msg)=>{if(!ok) throw Error(msg);};
    async function wait(label,test) {
        for(let n=0;n<900;n++){
            if(await test()) return;
            const err=pair("Error")?.textContent;
            if(err) throw Error(label+" "+err);
            await new Promise(resolve=>setTimeout(resolve,50));
        }
        throw Error(label);
    }
    const phase=p=>wait(p,()=>pair("Dialog")?.dataset.phase===p);
    async function open() {
        el("repository").click();
        await wait("menu",()=>el("repoPair")&&!el("repoPair").hidden);
        el("repoPair").click();
    }
    try {
        await wait("startup",()=>el("book").options.length>1 && el("status").innerText!=="正在读取…");
        el("workspace").click();
        await wait("workspace",()=>el("dialog").open);
        el("name").value=cfg.source;
        el("confirm").click();
        await wait("import",()=>!el("editor").inert&&!el("dialog").open && Number(el("book").value)>1);
        const book=Number(el("book").value);
        const target=(await act({op:"tree",book})).find(n=>n.title==="传输 🌱");
        await open();
        await phase("stopped");
        pair("Provider").value="s3";
        pair("Provider").dispatchEvent(new Event("change"));
        pair("Interval").value="1";
        for(const [name,key] of Object.entries({Endpoint:"endpoint",Region:"region",Bucket:"bucket",
            AccessKey:"access_key",Password:"secret_key",Key:"key",Repeat:"key"})) pair(name).value=cfg[key];
        pair("Preview").click();
        await phase("review");
        verify(!pair("Key").value&&!pair("Password").value, "empty secret fields");
        verify(pair("Confirm").disabled,"no implicit confirmation");
        pair("Inbound").click();
        verify(pair("Confirm").disabled,"two permissions");
        pair("Outbound").click();
        const timer=window.setTimeout;
        let scheduled=false;
        window.setTimeout=(fn,ms,...args)=>{
            if(ms===60000&&!scheduled){
                scheduled=true;
                return timer(fn,1500,...args);
            }
            return timer(fn,ms,...args);
        };
        pair("Confirm").click();
        await phase("waiting");
        verify(scheduled,"automatic schedule");
        window.setTimeout=timer;
        pair("Close").click();
        await wait("background",()=>!pair("Dialog"));
        await act({op:"edit",id:target.id,revision:1,edits:[{kind:"text",path:[0,0],text:"saved in the app"}]});
        await wait("scheduled upload",async()=>{
            const info=await status();
            if(info.phase==="blocked") throw Error(info.message);
            return info.uploads===1&&info.phase==="waiting"&&!pair("Busy");
        });
        const stored=await status();
        const {source,key,...site}=cfg;
        await wait("second device",async()=>{
            try{
                const head=await act({op:"transfer",request:{kind:"head",site:{provider:"s3",...site}}});
                return head.latest!==stored.latest && head.catalog_current && head.sequence_current;
            }catch{return false;}
        });
        await open();
        await phase("waiting");
        pair("Check").click();
        await wait("received",()=>pair("Undo")&&!pair("Undo").hidden&&!pair("Undo").inert);
        const checked=await status();
        verify(checked.downloads===1&&checked.uploads===1,"one pull and one send");
        verify((await act({op:"get",id:target.id})).body==="received in the app","peer edit");
        verify((await act({op:"tree",book})).some(n=>n.title==="远端子文档"&&n.parent===target.id),"remote addition");
        verify(pair("UndoApply").disabled,"consent before undo");
        pair("UndoTrust").click();
        pair("UndoApply").click();
        await phase("stopped");
        verify((await act({op:"get",id:target.id})).body==="saved in the app","undo");
        verify(!(await act({op:"tree",book})).some(n=>n.title==="远端子文档"),"undo addition");
        verify(pair("Status").textContent.includes("已撤销最近一批下载") &&
            !pair("Error").textContent,"undo status must not announce an error");
        pair("History").open=true;
        await wait("local recovery",()=>pair("Records").textContent.includes("写回前本地恢复点"));
        await invoke("finish",{error:""});
    } catch(err) {
        await invoke("finish",{error:String(err.message||err)+" "+(err.stack||"")});
    }
})();
