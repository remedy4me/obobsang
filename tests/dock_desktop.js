// Run in an isolated smoke profile. No arbitrary filesystem access in JS.
(async()=>{
    const el=id=>document.getElementById(id);
    const q=selector=>document.querySelector(selector);
    const invoke=(op,args={})=>window.__TAURI__.core.invoke("dispatch",{action:{op,...args}});
    const finish=error=>window.__TAURI__.core.invoke("finish",{error});
    const check=(ok,msg)=>{
        if (!ok) throw Error([msg,el("title")?.value,el("status")?.textContent,el("message")?.textContent,
            el("dialogError")?.textContent,el("dockTabs")?.textContent].join(" / "));
    };
    async function wait(label,fn){
        for (let i=0;i<250;i++) {
            if(fn())return;
            await new Promise(resolve=>setTimeout(resolve,50));
        }
        check(false,label);
    }
    const idle=()=>!el("editor").inert && el("documentDock").getAttribute("aria-busy")!=="true";
    const tabs=()=>[...document.querySelectorAll('#dockTabs [role="tab"]')];
    const tab=title=>tabs().find(button=>button.textContent===title);
    const key=(key,options)=>document.dispatchEvent(new KeyboardEvent("keydown",{key,bubbles:true,cancelable:true,...options}));
    const current=title=>idle() && el("title").value===title && tab(title)?.getAttribute("aria-selected")==="true";
    const type=(name,value)=>{
        el(name).value=value;
        el(name).dispatchEvent(new Event("input",{bubbles:true}));
    };
    const plain="<b>草稿</b>";
    try {
        await wait("bootstrap",()=>el("book")?.options.length>1 && idle() && el("status").textContent!=="正在读取…");
        if (window.dockFixture==="launch") {
            await wait("startup link",()=>current("定位目标") && el("reader").scrollTop>1400);
            check(tabs().length<=2 && !tab("后台更新"),"stale window tabs");
            await finish("");
            return;
        }
        el("new").click();
        await wait("plain",()=>idle() && !el("editor").hidden && tabs().length===1);
        type("title",plain);
        type("body","正文草稿\n".repeat(160));
        check(q(".dock-item.draft"),"unsaved indicator");
        el("workspace").click();
        await wait("import dialog",()=>el("dialog").open);
        type("name",window.dockFixture);
        el("confirm").click();
        await wait("import",()=>!el("dialog").open && idle() && tab(plain) && q('#items button[title="定位目标"]'));
        check(!q("#dockTabs b"),"title treated as markup");
        if(!current("定位目标"))q('#items button[title="定位目标"]').click();
        await wait("structured",()=>current("定位目标") && q('[data-target$="line195"]'));
        const book=el("book").value;
        el("reader").scrollTop=310;
        q('[data-target$="line195"]').click();
        await wait("same note jump",()=>idle() && el("reader").scrollTop>1400);
        const jump=el("reader").scrollTop;
        el("dockBack").click();
        await wait("back inside note",()=>current("定位目标") && Math.abs(el("reader").scrollTop-310)<4);
        key("ArrowRight",{altKey:true});
        await wait("forward inside note",()=>current("定位目标") && Math.abs(el("reader").scrollTop-jump)<4);
        q('[data-target$="line295"]').click();
        await wait("second note",()=>current("另一篇") && el("reader").scrollTop>1400);
        const second=Number(tab("另一篇").parentElement.dataset.id);
        check(tabs().length===3,"duplicate tab");
        key("1",{ctrlKey:true});
        await wait("switch to plain",()=>current(plain));
        const first=Number(tab(plain).parentElement.dataset.id);
        el("body").setSelectionRange(181,192,"backward");
        el("body").scrollTop=460;
        tab("定位目标").click();
        await wait("return to book",()=>current("定位目标") && el("book").value===book);
        key("ArrowLeft",{altKey:true});
        await wait("plain caret",()=>current(plain) && Math.abs(el("body").scrollTop-460)<4 && el("body").selectionStart===181);

        // Simulate updates committed by another window using normal store APIs.
        const space=await invoke("space_context");
        const events=new BroadcastChannel("obobsang-local-"+space.channel);
        const old=await invoke("get",{id:second});
        const revision=await invoke("save",{id:second,revision:old.revision,draft:{title:"后台更新",body:old.body}});
        events.postMessage({id:second});
        await wait("refresh inactive label",()=>tab("后台更新") && current(plain));
        tab("后台更新").click();
        await wait("changed location reset",()=>current("后台更新") && el("reader").scrollTop<5);
        tab(plain).click();
        await wait("plain again",()=>current(plain));
        await invoke("trash",{id:second,revision,trash:true});
        events.postMessage({id:second});
        await wait("recycled background note",()=>!tab("后台更新") && tabs().length===2);
        events.close();

        const local=await invoke("get",{id:first});
        await invoke("save",{id:first,revision:local.revision,draft:{title:"另一窗口",body:"已另存"}});
        type("body","冲突草稿，保留编辑");
        tab("定位目标").click();
        await wait("save failure",()=>idle() && !el("copy").hidden && el("status").textContent==="保存失败");
        check(current(plain) && el("body").value==="冲突草稿，保留编辑","draft lost on failed navigation");
        key("w",{ctrlKey:true});
        await wait("close rejected",()=>current(plain) && !el("copy").hidden);
        el("copy").click();
        await wait("draft copied",()=>current(plain+"（副本）"));
        key("w",{ctrlKey:true});
        await wait("close active",()=>idle() && tabs().length===2 && !tab(plain+"（副本）"));
        const inactive=q('#dockTabs [aria-selected="false"]');
        inactive.parentElement.querySelector(".dock-close").click();
        check(tabs().length===1,"close inactive");
        key("w",{ctrlKey:true});
        await wait("last tab",()=>idle() && el("editor").hidden && el("documentDock").hidden);
        await finish("");
    } catch(e){await finish(String(e)+" "+e.stack);}
})();
