// Only injected with OBOBSANG_TEST_EDITOR_PLUGIN in --features smoke.
(async () => {
    const el=id=>document.getElementById(id);
    const q=selector=>document.querySelector(selector);
    const finish=error=>window.__TAURI__.core.invoke("finish",{error});
    const input=(id,text)=>{
        el(id).value=text;
        el(id).dispatchEvent(new Event("input"));
    };
    const ready=id=>el(id)?.open && el(id).getAttribute("aria-busy")==="false";
    const blockReady=()=>el("blockEditor").open && !el("blockEditor").inert;
    const field=()=>q("#fields textarea");
    async function wait(label,predicate) {
        for (let i=0;i<240;i++) {
            if (predicate()) return;
            await new Promise(resolve=>setTimeout(resolve,50));
        }
        throw Error([label,...["status","message","pluginError","editorCommandError","blockError"]
            .map(id=>el(id)?.innerText||"")].join(" / "));
    }
    function check(value,label){if (!value) throw Error(label);}
    async function preview(area,start,end,key,after) {
        area.focus();
        area.setSelectionRange(start,end);
        el(area.id==="body"?"editorCommand":"blockCommand").click();
        await wait("grant",()=>ready("editorCommandDialog"));
        check(el("editorCommandPreview").disabled && el("editorCommandApply").hidden,"no automatic run");
        if (start!==end) check(el("editorCommandBefore").textContent===area.value.slice(start,end),"selection only");
        el("editorCommandLoad").click();
        await wait("load",()=>ready("editorCommandDialog") && !el("editorCommandPreview").disabled);
        check(el("editorCommandKey").options.length===3 && el("editorCommandKey").options[0].text==="给选区加引号","i18n");
        el("editorCommandKey").value=key;
        el("editorCommandKey").dispatchEvent(new Event("change"));
        el("editorCommandPreview").click();
        await wait("preview "+key,()=>ready("editorCommandDialog") && !el("editorCommandApply").hidden);
        check(el("editorCommandAfter").textContent===after,"wrong preview");
    }
    try {
        await wait("bootstrap",()=>el("book").options.length>1 && el("status").innerText!=="正在读取…");
        el("plugins").click();
        await wait("plugins",()=>ready("pluginsDialog"));
        input("pluginPath",window.editorPluginPath);
        el("pluginInstall").click();
        await wait("install",()=>ready("pluginsDialog") && q(".plugin-load")?.disabled);
        q(".plugin-toggle").click();
        await wait("enable",()=>ready("pluginsDialog") && !q(".plugin-load").disabled);
        q(".plugin-load").click();
        await wait("editor commands in manager",()=>ready("pluginsDialog") && q(".plugin-command")?.disabled);
        el("pluginsClose").click();
        await wait("close manager",()=>!el("pluginsDialog")?.open);
        el("new").click();
        await wait("new",()=>!el("editor").hidden && !el("editor").inert);
        input("title","Plain command");
        const original="前😀abc 后";
        input("body",original);
        await preview(el("body"),1,6,"quote","「😀abc」");
        check(el("body").value===original,"preview mutated body");
        el("editorCommandCancel").click();
        await wait("cancel",()=>!el("editorCommandDialog") && !el("editor").inert);
        check(el("body").value===original,"cancel changed note");
        await preview(el("body"),3,6,"caps","ABC");
        el("editorCommandApply").click();
        el("editorCommandApply")?.click();
        await wait("replace",()=>!el("editor").inert && el("body").value==="前😀ABC 后");
        el("history").click();
        await wait("history",()=>el("dialog").open && q("#versions button"));
        q("#versions button").click();
        await wait("restore",()=>!el("dialog").open && !el("editor").inert && el("body").value===original);
        await preview(el("body"),1,1,"marker","【待核对】");
        el("editorCommandApply").click();
        await wait("insert",()=>!el("editor").inert && el("body").value==="前【待核对】😀abc 后");
        const doc={ID:"20261027110000-edit001",Type:"NodeDocument",Spec:"2",Properties:{title:"Rich command"},
            Children:[{ID:"20261027110000-edit002",Type:"NodeParagraph",Children:[
                {Type:"NodeTextMark",TextMarkType:"strong",TextMarkTextContent:"A &amp; B"},
                {Type:"NodeTextMark",TextMarkType:"tag",TextMarkTextContent:"保护"}
            ]}]};
        const files=new DataTransfer();
        files.items.add(new File([JSON.stringify(doc)],doc.ID+".sy"));
        el("files").files=files.files;
        el("files").dispatchEvent(new Event("change"));
        await wait("rich",()=>!el("editor").inert && q("#reader strong")?.textContent==="A & B");
        el("blocks").click();
        await wait("blocks",()=>blockReady() && field()?.value==="A & B");
        el("fields").querySelectorAll("textarea")[1].focus();
        el("blockCommand").click();
        check(!el("editorCommandDialog") && el("blockError").textContent.includes("普通文字"),"tag protection");
        field().value="draft";
        field().focus();
        el("blockCommand").click();
        await wait("draft guard",()=>blockReady() && el("blockError").textContent.includes("先保存"));
        check(!el("editorCommandDialog") && field().value==="draft","draft preserved");
        field().value="A & B";
        await preview(field(),2,3,"quote","「&」");
        el("editorCommandApply").click();
        await wait("styled replace",()=>blockReady() && field()?.value==="A 「&」 B" && !el("blockUndo").disabled);
        el("blockUndo").click();
        await wait("undo",()=>blockReady() && field()?.value==="A & B" && !el("blockRedo").disabled);
        el("blockRedo").click();
        await wait("redo",()=>blockReady() && field()?.value==="A 「&」 B");
        el("blockCancel").click();
        await wait("rich close",()=>!el("blockEditor").open && q("#reader strong")?.textContent==="A 「&」 B");
        await finish("");
    } catch (e) {
        await finish(String(e));
    }
})();
