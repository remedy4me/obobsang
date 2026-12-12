// Synthetic DataTransfer, real WebKit ranges and native parse/save operations.
// Does not access the user's system clipboard.
window.runClipboardSmoke = async (el,wait) => {
    const reader=el("reader");
    const previous=()=>el("items").querySelector('button[aria-current="true"]')?.textContent;
    const before=previous();
    const key=i=>"2026122300000"+i+"-clip00"+i;
    const fixture={ID:key(0),Type:"NodeDocument",Properties:{id:key(0),title:"跨段剪贴验证"},Spec:"2",
        Children:["首段","末段",""].map((Data,i)=>({ID:key(i+1),Type:"NodeParagraph",Properties:{id:key(i+1)},
            Children:Data ? [{Type:"NodeText",Data}] : []}))};
    const files=new DataTransfer();
    files.items.add(new File([JSON.stringify(fixture)],fixture.ID+".sy"));
    el("files").files=files.files;
    el("files").dispatchEvent(new Event("change"));
    const byId=i=>reader.querySelector('[data-block="'+key(i)+'"]');
    const active=()=>reader.querySelector('[contenteditable="true"]');
    const check=(ok,step)=>{if (!ok) throw Error(step+" / "+el("liveReason").textContent+" / "+reader.textContent);};
    const send=(target,type,clipboardData)=>{
        const event=new Event(type,{bubbles:true,cancelable:true});
        Object.defineProperty(event,"clipboardData",{value:clipboardData});
        target.dispatchEvent(event);
        check(event.defaultPrevented,"native "+type+" not prevented");
    };
    const put=values=>{
        const data=new DataTransfer();
        for (const [type,value] of Object.entries(values)) data.setData(type,value);
        send(active(),"paste",data);
    };
    const select=(from,to)=>{
        const leaf=host=>document.createTreeWalker(host,NodeFilter.SHOW_TEXT).nextNode();
        const range=document.createRange();
        range.setStart(leaf(from),1);
        range.setEnd(leaf(to),1);
        getSelection().removeAllRanges();
        getSelection().addRange(range);
    };
    await wait("load clipboard fixture",()=>!el("editor").inert && el("title").value===fixture.Properties.title &&
        !el("liveOpen").hidden && byId(3));
    el("liveOpen").click();
    el("liveSelect").click();
    check(!active(),"cross-paragraph mode");
    select(byId(1),byId(2));
    const data=new DataTransfer();
    send(reader,"copy",data);
    check(data.getData("text/plain")==="段\n末" && data.getData("text/html").includes("data-siyuan"),"copy rich range");
    send(reader,"cut",new DataTransfer());
    check(!byId(2) && active()===byId(1) && active().textContent==="首段","cut range");
    el("liveUndo").click();
    check(byId(2)?.textContent==="末段","undo cut");
    el("liveSelect").click();
    select(byId(1),byId(2));
    el("liveReplace").click();
    const input=el("liveReplacement").querySelector("textarea");
    input.dispatchEvent(new Event("compositionstart"));
    input.value="中文";
    input.dispatchEvent(new Event("input"));
    check(el("liveReplaceApply").disabled,"replacement while composing");
    input.dispatchEvent(new Event("compositionend"));
    el("liveReplaceApply").click();
    check(active()===byId(1) && byId(1).textContent==="首中文段","replace text selection");
    el("liveUndo").click();
    check(byId(2)?.textContent==="末段","undo replacement");
    byId(3).click();
    send(active(),"paste",data);
    await wait("repaste serialized clipboard",()=>byId(3)?.textContent==="段" && active()?.textContent==="末");
    el("liveUndo").click();
    await wait("undo paste",()=>active()===byId(3) && !active().textContent);
    put({"text/html":"<h2>剪贴标题</h2><p><strong>粗体</strong> <em>斜体</em></p>","text/plain":"纯文本备用"});
    await wait("semantic HTML paste",()=>active()?.querySelector("strong")?.textContent==="粗体" &&
        active().querySelector("em")?.textContent==="斜体" && el("headings").textContent.includes("剪贴标题"));
    check(byId(3)?.localName==="h2","promote blank block");
    el("liveUndo").click();
    await wait("undo heading",()=>byId(3)?.localName==="p" && !el("headings").textContent.includes("剪贴标题"));
    el("liveRedo").click();
    await wait("redo heading",()=>byId(3)?.localName==="h2" && active()?.querySelector("em"));
    el("livePasteMode").click();
    put({"text/plain":"**Markdown**"});
    await wait("Markdown clipboard",()=>active()?.textContent.endsWith("Markdown") && active().querySelectorAll("strong").length===2);
    el("blocks").click();
    await wait("save rich clipboard",()=>el("blockEditor").open && !el("blockEditor").inert);
    el("blockCancel").click();
    await wait("close advanced editor",()=>!el("blockEditor").open && !el("editor").inert);
    const api=action=>window.__TAURI__.core.invoke("dispatch",{action});
    const {id}=await api({op:"open_link",link:"siyuan://blocks/"+key(1)});
    const {revision}=await api({op:"get",id});
    const {Children}=await api({op:"document",id,revision});
    check(Children.length===4 && Children[2].ID===key(3) && Children[2].HeadingLevel===2 &&
        Children[3].Children.at(-1).TextMarkType==="strong" &&
        Children[3].Children.at(-1).TextMarkTextContent==="Markdown","stored clipboard");
    el("remove").click();
    await wait("retire clipboard fixture",()=>!el("editor").inert && el("title").value!==fixture.Properties.title);
    const prior=[...el("items").querySelectorAll("button[aria-current]")].find(b=>b.textContent===before);
    if (prior && before!==previous()) {
        prior.click();
        await wait("return after clipboard fixture",()=>!el("editor").inert && previous()===before);
    }
};
