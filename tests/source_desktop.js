// WebKit textarea selection, native history, safe previews and real IPC.
window.runSourceSmoke=async(el,wait)=>{
    const fixture=window.testSource,reader=el("reader");
    const previous=()=>el("items").querySelector('button[aria-current="true"]')?.textContent;
    const before=previous();
    const files=new DataTransfer();
    files.items.add(new File([JSON.stringify(fixture)],fixture.ID+".sy"));
    el("files").files=files.files;
    el("files").dispatchEvent(new Event("change"));
    const [code,quote,paragraph]=fixture.Children;
    const math=quote.Children[1];
    const row=n=>reader.querySelector('[data-block="'+n.ID+'"]');
    const ready=()=>!el("editor").inert && el("status").textContent.includes("已保存");
    const text=()=>el("liveSourceText");
    const key=(node,key,extra={})=>node.dispatchEvent(new KeyboardEvent("keydown",{key,bubbles:true,cancelable:true,...extra}));
    function input(node,value) {
        node.value=value;
        node.dispatchEvent(new Event("input",{bubbles:true}));
    }
    function check(ok,step) {
        if (!ok) throw Error([step,el("liveSourceError")?.textContent,el("liveReason").textContent,
            el("message").textContent,text()?.value].join(" / "));
    }
    await wait("load source fixture",()=>ready() && el("title").value===fixture.Properties.title && row(code)?.querySelector(".liveSourceEdit"));
    key(row(code),"F2");
    check(text()?.value===code.Children[2].Data && document.activeElement===text(),"F2 opens code");
    el("liveSourceTab").value="2";
    el("liveSourceTab").dispatchEvent(new Event("change"));
    const offset=text().value.indexOf("中文");
    text().setSelectionRange(offset,offset+2,"backward");
    key(text(),"Tab");
    check(text().value.includes("  中文"),"indent selection");
    key(text(),"z",{ctrlKey:true});
    check(text().value===code.Children[2].Data && text().selectionStart===offset &&
        text().selectionEnd===offset+2,"restore code selection");
    key(text(),"y",{ctrlKey:true});
    check(text().value.includes("  中文"),"redo indentation");
    key(text(),"Tab",{shiftKey:true});
    check(text().value===code.Children[2].Data,"unindent selection");
    text().setSelectionRange(offset-1,offset-1);
    key(text(),"Enter");
    check(text().value.startsWith("if (x) {\n  \n"),"continue indentation");
    input(el("liveSourceLanguage"),"rust");
    text().focus();
    const codeValue='println!("<img src=x>"); // 中文🌱';
    text().dispatchEvent(new Event("compositionstart",{bubbles:true}));
    input(text(),codeValue);
    key(text(),"Tab");
    check(text().value===codeValue,"IME source selection");
    text().dispatchEvent(new Event("compositionend",{bubbles:true}));
    await wait("safe live code preview",()=>el("liveSourcePreview")?.querySelector('pre[data-language="rust"] code')?.textContent===codeValue);
    check(!el("liveSourcePreview").querySelector("img"),"literal code preview");
    key(text(),"s",{ctrlKey:true});
    await wait("save code in place",()=>ready() && text()?.value===codeValue);
    key(text(),"ArrowDown",{altKey:true});
    check(el("liveSourcePanel")===row(math) && text().value===math.Children[1].Data,"enter nested math");
    input(text(),"");
    key(text(),"ArrowDown",{altKey:true});
    check(text() && el("liveSourceError").textContent,"empty formula protected");
    const root="\\sqrt{z}";
    input(text(),root);
    await wait("live math preview",()=>el("liveSourcePreview")?.querySelector("math msqrt"));
    key(text(),"ArrowDown",{altKey:true});
    check(!text() && row(paragraph).isContentEditable,"return to prose");
    el("liveFormula").click();
    input(el("liveObjectText"),"a < b");
    await wait("inline formula preview",()=>el("liveObjectMathPreview")?.querySelector("math"));
    el("liveObjectApply").click();
    const token=()=>row(paragraph).querySelector('.liveToken[data-object="formula"]');
    check(token(),"insert inline formula");
    token().click();
    check(el("liveObjectText").value==="a < b","edit inline math");
    input(el("liveObjectText"),"x < y");
    el("liveObjectApply").click();
    el("liveSlash").click();
    input(el("liveSlashFilter"),"code");
    key(el("liveSlashFilter"),"Enter");
    input(el("liveSlashSource"),"initial");
    el("liveSlashApply").click();
    const added=row(paragraph).previousElementSibling;
    added.querySelector(".liveSourceEdit").click();
    check(text()?.value==="initial","edit unsaved slash block");
    input(text(),"immediate");
    key(text(),"Escape");
    await wait("source editor saves on exit",()=>ready() && !text() && !el("liveOpen").hidden);
    const addedId=row(paragraph).previousElementSibling.dataset.block;
    const api=action=>window.__TAURI__.core.invoke("dispatch",{action});
    const {id}=await api({op:"open_link",link:"siyuan://blocks/"+code.ID});
    const {revision}=await api({op:"get",id});
    const {Children:[first,nested,extra,body]}=await api({op:"document",id,revision});
    check(first.ID===code.ID && first.Children[2].Data===codeValue && first.Children[1].CodeBlockInfo===btoa("rust")
        && first.Properties["custom-keep"]==="保留" && nested.Children[1].ID===math.ID &&
        nested.Children[1].Children[1].Data===root && extra.ID===addedId && extra.Children[2].Data==="immediate"
        && body.ID===paragraph.ID && body.Children[0].TextMarkInlineMathContent==="x < y","stored sources");
    row(math).querySelector(".formula-display").click();
    await wait("reader formula source after edits",()=>el("formulaDialog")?.open && el("formulaSource").textContent===root);
    el("formulaClose").click();
    el("remove").click();
    await wait("retire source fixture",()=>!el("editor").inert && el("title").value!==fixture.Properties.title);
    const prior=[...el("items").querySelectorAll("button[aria-current]")].find(b=>b.textContent===before);
    if (prior && before!==previous()) {
        prior.click();
        await wait("return after source fixture",()=>!el("editor").inert && previous()===before);
    }
};
