// Injected only for the dedicated PDF smoke build scenario.
(async () => {
    const el = id => document.getElementById(id);
    const q = selector => document.querySelector(selector);
    const finish = error => window.__TAURI__.core.invoke("finish",{error});
    async function until(label,test) {
        for (let i=0; i<320; ++i) {
            if (test()) return;
            await new Promise(resolve=>setTimeout(resolve,50));
        }
        throw Error([label,el("pdfError")?.textContent,el("dialogError")?.textContent,
            el("message")?.innerText,el("status")?.innerText].join(" / "));
    }
    const ready = page => el("pdfDialog")?.getAttribute("aria-busy")==="false" &&
        Number(el("pdfPage").value)===page && el("pdfImage").naturalWidth>0;
    try {
        await until("bootstrap",()=>el("book").options.length>1 && el("status").innerText!=="正在读取…");
        el("workspace").click();
        el("name").value = window.testPDF;
        el("confirm").click();
        await until("import",()=>!el("dialog").open && !el("editor").inert && q("#reader .pdf-link"));
        q("#reader .pdf-link").click();
        await until("real first page",()=>ready(1) && q(".pdf-word")?.textContent==="Rust" &&
            el("pdfCount").textContent.includes("2"));
        const old = q('#pdfList [data-annotation="20261027110000-ann0001"]');
        old.click();
        if (el("pdfExcerpt").value!=="A < B" || !q("#pdfMarks .current")) throw Error("original annotation");
        el("pdfPlus").click();
        if (el("pdfZoom").textContent!=="125%") throw Error("zoom");
        el("pdfNext").click();
        await until("rotation",()=>ready(2) && q(".pdf-word")?.textContent==="Rotated" &&
            el("pdfImage").naturalWidth>el("pdfImage").naturalHeight);
        const range=document.createRange();
        range.selectNodeContents(q(".pdf-word > span"));
        const selection=window.getSelection();
        selection.removeAllRanges();
        selection.addRange(range);
        el("pdfCapture").click();
        if (el("pdfExcerpt").value!=="Rotated") throw Error("selection: "+el("pdfError").textContent);
        el("pdfNote").value="批注回读";
        el("pdfNote").dispatchEvent(new Event("input",{bubbles:true}));
        el("pdfPrev").click();
        el("pdfClose").click();
        if (el("pdfDecision").hidden || !ready(2)) throw Error("dirty protection");
        el("pdfBack").click();
        el("pdfCite").click();
        el("pdfCite")?.click();
        const citation = () => q("#reader .pdf-link[data-annotation]");
        await until("save and cite",()=>!el("pdfDialog") && !el("editor").inert &&
            citation()?.textContent.includes("Rotated") && el("reader").innerText.includes("批注回读"));
        citation().click();
        await until("follow saved citation",()=>ready(2) && el("pdfExcerpt").value==="Rotated" &&
            q("#pdfMarks .current"));
        el("pdfRemove").click();
        await until("reference impact",()=>ready(2) && !el("pdfDecision").hidden &&
            el("pdfQuestion").textContent.includes("1 个引用块"));
        el("pdfBack").click();
        el("pdfPrev").click();
        await until("back to first page",()=>ready(1));
        el("pdfPair").click();
        await until("adjacent rotated page",()=>ready(1) && q("#pdfWordsNext .pdf-word")?.textContent==="Rotated");
        const start=q("#pdfWords .pdf-word:last-child > span").firstChild;
        const end=q("#pdfWordsNext .pdf-word > span").firstChild;
        const cross=document.createRange();
        cross.setStart(start,0);
        cross.setEnd(end,end.length);
        selection.removeAllRanges();
        selection.addRange(cross);
        el("pdfCapture").click();
        if (el("pdfExcerpt").value!=="book Rotated" || !q("#pdfMarks .current") || !q("#pdfMarksNext .current"))
            throw Error("cross-page selection: "+el("pdfExcerpt").value);
        const set=(id,value,event="change")=>{
            el(id).value=value;
            el(id).dispatchEvent(new Event(event,{bubbles:true}));
        };
        set("pdfStyle","border");
        set("pdfColor","7");
        el("pdfSave").click();
        await until("two marked pages",()=>ready(1) && q("#pdfMarksNext .current.border") &&
            el("pdfSave").hidden && el("pdfLocations").children.length===2);
        const mark=q("#pdfMarks .current").dataset.mark;
        set("pdfExcerpt","双页 <img src=x>","input");
        set("pdfColor","4");
        el("pdfNext").click();
        if (!ready(1) || !el("pdfRemove").disabled || el("pdfSave").hidden) throw Error("edit guard");
        el("pdfSave").click();
        await until("same annotation updated",()=>ready(1) && el("pdfSave").hidden &&
            q("#pdfMarks .current")?.dataset.mark===mark && el("pdfExcerpt").value==="双页 <img src=x>");
        if (q("#pdfTools img")) throw Error("annotation text interpreted as HTML");
        el("pdfPair").click();
        await until("single page layout",()=>ready(1) && !el("pdfSheetNext"));
        q('#pdfLocations [data-page="2"]').click();
        await until("jump to part",()=>ready(2) && q("#pdfMarks .current.border")?.dataset.mark===mark &&
            el("pdfColor").value==="4" && el("pdfExcerpt").value==="双页 <img src=x>");
        el("pdfRemove").click();
        await until("no active references",()=>ready(2) && !el("pdfDecision").hidden);
        if (el("pdfQuestion").textContent.includes("个引用块")) throw Error("unrelated citation");
        el("pdfConfirm").click();
        await until("delete across pages",()=>ready(2) && el("pdfEdit").hidden &&
            !q('#pdfList [data-annotation="'+mark+'"]') && !q('#pdfMarks [data-mark="'+mark+'"]'));
        el("pdfClose").click();
        await until("close",()=>!el("pdfDialog"));
        await finish("");
    } catch (error) {
        await finish(String(error));
    }
})();
