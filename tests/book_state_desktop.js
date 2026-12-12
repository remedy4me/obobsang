// Isolated smoke database only. Verify actual dialog controls + IPC + list
// visibility as well as a stale dialog whose snapshot was changed elsewhere.
(async () => {
    const el = id => document.getElementById(id);
    const query = selector => el("bookManager")?.querySelector(selector);
    const path = (book,action) => (book ? '[data-book="'+book+'"] ' : "") + '[data-action="'+action+'"]';
    const idle = () => !el("editor").inert && !el("bookManager")?.inert;
    const invoke = (op,args={}) => window.__TAURI__.core.invoke("dispatch",{action:{op,...args}});
    const finish = error => window.__TAURI__.core.invoke("finish",{error});
    const wait = async (label,fn) => {
        for (let i=0;i<160;i++){
            if (fn()) return;
            await new Promise(resolve => setTimeout(resolve,50));
        }
        throw Error([label,el("status").textContent,el("message").textContent,el("bookManager")?.textContent].join(" / "));
    };
    const input = (id,value) => {
        el(id).value=value;
        el(id).dispatchEvent(new Event("input",{bubbles:true}));
    };
    const action = async (book,name,condition) => {
        const button = query(path(book,name));
        if (!button || button.disabled) throw Error("unavailable: "+book+" "+name);
        button.click();
        await wait(name,() => idle() && condition());
    };
    const manager = async () => {
        el("manageBooks").click();
        await wait("open manager",() => idle() && el("bookManager")?.open);
    };
    const done = () => action(null,"done",() => !el("bookManager"));
    try {
        await wait("ready",() => idle() && el("book").options.length===2 && el("status").textContent==="本地工作区");
        el("new").click();
        await wait("note",() => idle() && !el("editor").hidden);
        input("title","笔记本管理回归");
        input("body","草稿 📝");
        await manager();
        await action(1,"close",() => query(path(1,"open")) && el("editor").hidden && el("book").options.length===1);
        if (!el("new").disabled || el("items").childElementCount) throw Error("stale sidebar");
        await action(1,"ask",() => query(path(null,"trash")));
        await action(null,"cancel",() => query(path(1,"open")));
        await action(1,"ask",() => query(path(null,"trash")));
        await action(null,"trash",() => !query(path(1,"open")));
        await action(null,"bin",() => query(path(1,"restore")));
        await action(1,"restore",() => !query(path(1,"restore")));
        await action(null,"available",() => query(path(1,"open")));
        await action(1,"open",() => el("items").textContent.includes("笔记本管理回归"));
        await done();
        el("items").querySelector("button").click();
        await wait("contents preserved",() => idle() && !el("editor").hidden && el("body").value==="草稿 📝");
        el("add").click();
        await wait("add",() => el("dialog").open && !el("confirm").disabled);
        input("name","第二本");
        el("confirm").click();
        await wait("second",() => !el("dialog").open && idle() && el("book").value==="2");
        await manager();
        await action(2,"up",() => el("book").options[1].value==="2");
        await action(1,"pin",() => el("book").options[1].value==="1");
        // Simulate another window committing between preview and confirmation.
        await action(2,"ask",() => query(path(null,"trash")));
        const {stamp}=await invoke("book_catalog");
        await invoke("change_book",{book:1,stamp,change:"unpin"});
        await action(null,"trash",() => query('[role="status"]').textContent.includes("刷新"));
        await action(null,"refresh",() => query(path(1,"pin")));
        await action(1,"pin",() => query(path(1,"unpin")));
        await action(2,"ask",() => query(path(null,"trash")));
        await action(null,"trash",() => el("book").options.length===2);
        await done();
        await finish("");
    } catch (error) {
        await finish(String(error)+" "+error.stack);
    }
})();
