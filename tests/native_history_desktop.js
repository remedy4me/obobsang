// Isolated WebKit smoke profile, driven by native_history_desktop.py.
(async()=>{
    const el=id=>document.getElementById(id);
    const h=name=>el("nativeHistory"+name);
    const finish=error=>window.__TAURI__.core.invoke("finish",{error});
    const ready=()=>h("Dialog")?.getAttribute("aria-busy")==="false";
    const reading=text=>!el("dialog").open && !h("Dialog") && !el("editor").inert &&
        el("reader").textContent.includes(text);
    const rows=()=>h("List").querySelectorAll("button[data-entry]");
    async function wait(label,test) {
        for (let i=0;i<220;i++) {
            if (test()) return;
            await new Promise(resolve=>setTimeout(resolve,50));
        }
        throw Error([label,h("Error")?.textContent,el("status")?.textContent,
            el("message")?.textContent,el("dialogError")?.textContent].join(" / "));
    }
    async function restore(text) {
        h("Restore").click();
        if (h("Decision").hidden) throw Error("missing confirmation");
        h("Cancel").click();
        if (!h("Decision").hidden || h("Comparison").hidden) throw Error("cancel");
        h("Restore").click();
        h("Confirm").click();
        h("Confirm").click();
        await wait("restore "+text,()=>reading(text));
    }
    try {
        await wait("bootstrap",()=>el("book").options.length>1 && el("status").innerText!=="正在读取…");
        el("workspace").click();
        el("name").value=window.testNativeHistory;
        el("confirm").click();
        await wait("import",()=>reading("current text"));
        const block=el("reader").querySelector('[data-block="20261027110000-par0001"]');
        block.dispatchEvent(new MouseEvent("dblclick",{bubbles:true,cancelable:true}));
        const leaf=block.querySelector("[data-live-run]").firstChild;
        getSelection().setBaseAndExtent(leaf,0,leaf,leaf.length);
        block.dispatchEvent(new InputEvent("beforeinput",{bubbles:true,cancelable:true,
            inputType:"insertText",data:"live edit"}));
        if (!block.textContent.includes("live edit")) throw Error("inline typing");
        el("history").click();
        await wait("local history",()=>el("dialog").open && h("Note"));
        h("Note").click();
        await wait("archive",()=>ready() && h("ImportBox").open && h("Only").checked);
        h("Path").value=window.testNativeHistory;
        h("Import").click();
        await wait("filtered list",()=>ready() && h("Report").textContent.includes("新增 2 份") && rows().length===1);
        rows()[0].click();
        await wait("compare",()=>ready() && !h("Comparison").hidden && h("Current").value.includes("live edit")
            && h("Past").value.includes("archived text") && !h("Diff").hidden);
        h("Diff").click();
        await restore("archived text");
        el("resources").click();
        await wait("book resources",()=>el("dialog").open && h("Book"));
        h("Book").click();
        await wait("book history",()=>ready() && rows().length===2);
        h("Op").value="delete";
        h("Op").dispatchEvent(new Event("change"));
        await wait("deletion filter",()=>ready() && rows().length===1 && rows()[0].dataset.doc.endsWith("doc0002"));
        rows()[0].click();
        await wait("orphan",()=>ready() && !h("Comparison").hidden && !h("Current").value &&
            h("Past").value.includes("orphan text"));
        await restore("orphan text");
        await finish("");
    } catch (error) {await finish(String(error)+" "+error.stack);}
})();
