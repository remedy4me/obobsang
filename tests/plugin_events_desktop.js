// Only injected with OBOBSANG_TEST_PLUGIN_EVENTS in --features smoke.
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
    const command=()=>ready("editorCommandDialog");
    const item=i=>q('#editorCommandMenuList button[data-index="'+i+'"]');
    async function select(area,start,end,block=false){
        area.focus();
        area.setSelectionRange(start,end);
        el(area.id==="body"?"editorCommand":"blockCommand").click();
        await wait("grant",command);
        check(!el("editorCommandMenuList").childElementCount && el("editorCommandApply").hidden,"no automatic run");
        check(el("editorCommandMenuScope").textContent.includes("obobsang-events"),"scope plugin");
        check(el("editorCommandMenuBlock").hidden===!block,"exact block only");
        if(start!==end)check(el("editorCommandBefore").textContent===area.value.slice(start,end),"authorized selection");
    }
    async function menu(kind="Content"){
        el("editorCommandMenu"+kind).click();
        await wait(kind+" menu",()=>command() && item(0));
        check(el("editorCommandApply").hidden,"no direct write");
    }
    async function preview(index,after){
        const chosen=item(index);
        check(!chosen.disabled,"enabled item");
        chosen.click();
        chosen.click();
        await wait("preview",()=>command() && !el("editorCommandApply").hidden);
        check(el("editorCommandAfter").textContent===after,"proposed text");
        check(!item(index),"one use");
    }
    async function cancel(){
        el("editorCommandCancel").click();
        await wait("cancel",()=>!el("editorCommandDialog"));
    }
    try{
        await wait("bootstrap",()=>el("book").options.length>1 && el("status").innerText!=="正在读取…");
        el("plugins").click();
        await wait("plugins",()=>ready("pluginsDialog"));
        input("pluginPath",window.eventFixture);
        el("pluginInstall").click();
        await wait("disabled",()=>ready("pluginsDialog") && q(".plugin-load")?.disabled);
        q(".plugin-toggle").click();
        await wait("enabled",()=>ready("pluginsDialog") && !q(".plugin-load").disabled);
        el("pluginsClose").click();
        await wait("close manager",()=>!el("pluginsDialog")?.open);
        el("new").click();
        await wait("new",()=>!el("editor").hidden && !el("editor").inert);
        input("title","Plain event");
        const body=el("body"), original="前😀abc 后";
        input("body",original);
        await select(body,1,1);
        await menu();
        check(item(0).disabled && item(3).disabled,"empty caret");
        await cancel();
        await wait("plain",()=>!el("editor").inert);
        await select(body,1,6);
        await menu();
        check(item(0).textContent==="给选区加引号" && item(3).textContent==="转为大写","order and labels");
        check(q("#editorCommandMenuList hr") && q("#editorCommandMenuList strong"),"separator and submenu");
        await preview(0,"「😀abc」");
        check(body.value===original,"preview changed note");
        await cancel();
        await wait("cancelled",()=>!el("editor").inert && body.value===original);
        await select(body,3,6);
        await menu();
        const abandoned=item(0);
        el("editorCommandLoad").click();
        await wait("ordinary command",()=>command() && !el("editorCommandPreview").disabled);
        abandoned.click();
        check(command() && !item(0) && el("editorCommandApply").hidden,"switch revoked menu");
        await menu();
        await preview(3,"ABC");
        el("editorCommandApply").click();
        await wait("replace",()=>!el("editor").inert && body.value==="前😀ABC 后");
        const block="20261027110000-evnt002";
        const doc={ID:"20261027110000-evnt001",Type:"NodeDocument",Spec:"2",Properties:{title:"Rich event"},
            Children:[{ID:block,Type:"NodeParagraph",Children:[
                {Type:"NodeTextMark",TextMarkType:"strong",TextMarkTextContent:"A &amp; B"}
            ]}]};
        const files=new DataTransfer();
        files.items.add(new File([JSON.stringify(doc)],doc.ID+".sy"));
        el("files").files=files.files;
        el("files").dispatchEvent(new Event("change"));
        await wait("rich",()=>!el("editor").inert && q("#reader strong")?.textContent==="A & B");
        el("blocks").click();
        await wait("blocks",()=>blockReady() && field()?.value==="A & B");
        await select(field(),0,1);
        check(!el("editorCommandMenuBlockScope").textContent.includes(block),"no partial disclosure");
        await cancel();
        await wait("block ready",blockReady);
        await select(field(),0,5,true);
        const scope=el("editorCommandMenuBlockScope").textContent;
        check(scope.includes(block) && scope.includes("NodeParagraph"),"block scope");
        await menu("Block");
        item(0).click();
        await wait("info",()=>command() && el("editorCommandMessages").textContent.includes(block));
        check(el("editorCommandApply").hidden,"message only");
        await menu("Block");
        await preview(1,"【待核对】A & B");
        el("editorCommandApply").click();
        await wait("styled replace",()=>blockReady() && field()?.value==="【待核对】A & B" && !el("blockUndo").disabled);
        el("blockUndo").click();
        await wait("undo",()=>blockReady() && field()?.value==="A & B" && !el("blockRedo").disabled);
        el("blockRedo").click();
        await wait("redo",()=>blockReady() && field()?.value==="【待核对】A & B");
        el("blockCancel").click();
        await wait("rich close",()=>!el("blockEditor").open && q("#reader strong")?.textContent==="【待核对】A & B");
        await finish("");
    }catch(e){await finish(String(e));}
})();
