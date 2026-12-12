// Real WebKit ranges and native save. Keep every imported ID separate from
// nested_desktop.js, including the internal reference target.
window.runCrossSmoke=async(el,wait)=>{
    const reader=el("reader"), previous=()=>el("items").querySelector('button[aria-current="true"]')?.textContent;
    const before=previous();
    const ids=new Map();
    const fixture=JSON.parse(window.nestedSource.replace(/\d{14}-[a-z0-9]{7}/g,id=>{
        if (!ids.has(id)) ids.set(id,"20261229000100-rng"+String(ids.size).padStart(4,"0"));
        return ids.get(id);
    }));
    fixture.Properties.title="跨层选区验证";
    const files=new DataTransfer();
    files.items.add(new File([JSON.stringify(fixture)],fixture.ID+".sy"));
    el("files").files=files.files;
    el("files").dispatchEvent(new Event("change"));
    const [tasks,quote,superblock,link]=fixture.Children;
    const [first,second]=tasks.Children;
    const inner=first.Children[3].Children[0].Children[0], next=second.Children[1];
    const start=first.Children[1], end=quote.Children[1], heading=superblock.Children[2];
    const row=n=>reader.querySelector('[data-block="'+n.ID+'"]');
    const active=()=>reader.querySelector('[contenteditable="true"]');
    const check=(value,step)=>{if(!value) throw Error(step+" / "+el("message").textContent+" / "+el("liveReason").textContent);};
    const key=(key,opts={})=>(active() || reader).dispatchEvent(new KeyboardEvent("keydown",{bubbles:true,cancelable:true,key,...opts}));
    const data=type=>{
        const clip=new DataTransfer(), event=new Event(type,{bubbles:true,cancelable:true});
        Object.defineProperty(event,"clipboardData",{value:clip});
        reader.dispatchEvent(event);
        check(event.defaultPrevented,type+" not intercepted");
        return clip.getData("text/plain");
    };
    function select(from,to,a=0,b=1) {
        if (active()) el("liveSelect").click();
        const leaf=n=>document.createTreeWalker(row(n),NodeFilter.SHOW_TEXT).nextNode();
        getSelection().setBaseAndExtent(leaf(from),a,leaf(to),b);
    }
    const ready=()=>!el("editor").inert && el("status").textContent.includes("已保存");
    await wait("load cross-range fixture",()=>ready() && el("title").value===fixture.Properties.title && row(next));
    el("liveOpen").click();
    select(start,end,1,1);
    const copied="🌱乙\n接续\n内层条目\n下一项\n前";
    check(data("copy")===copied,"copy across list, task and quote");
    check(data("cut")===copied && active()===row(start) && row(start).textContent==="甲" &&
        row(inner).textContent==="" && row(end).textContent==="段","cut retained IDs and suffix");
    el("liveUndo").click();
    check(row(inner).textContent==="内层条目" && row(start).textContent==="甲🌱乙","single undo frame");
    select(next,link);
    key("Delete");
    check(row(next).textContent==="下一项" && row(link).querySelector(".reference"),"protected reference");
    select(inner,end,1,1);
    key("Enter");
    const input=el("liveReplacement").querySelector("textarea");
    input.value="一\n二\n三\n四";
    input.dispatchEvent(new Event("input"));
    el("liveReplaceApply").click();
    check(el("liveReplacement")?.open && row(inner).textContent==="内层条目","line overflow atomic rejection");
    input.value="层\n新任务\n新";
    input.dispatchEvent(new Event("input"));
    el("liveReplaceApply").click();
    check(row(inner).textContent==="内层" && row(next).textContent==="新任务" &&
        active()===row(end) && row(end).textContent==="新段","replace across containers");
    select(next,end);
    key("3",{ctrlKey:true,altKey:true,isComposing:true});
    check(row(next).localName==="p","IME shortcut suppressed");
    key("3",{ctrlKey:true,altKey:true});
    check(row(next).localName==="h3" && row(end).localName==="h3","convert multiple headings");
    select(inner,end);
    key("b",{ctrlKey:true});
    check(row(inner).querySelector("strong")?.textContent==="内层" &&
        row(next).querySelector("strong")?.textContent==="新任务" &&
        row(end).querySelector("strong")?.textContent==="新","style across task list and quote");
    key("ArrowDown",{altKey:true,shiftKey:true});
    check(!active() && data("copy")==="段\n中段","keyboard extension");
    key("Escape");
    check(active()===row(quote.Children[2]),"keyboard return");
    el("liveDone").click();
    await wait("save cross-container selection",()=>ready() && !el("liveOpen").hidden);
    const api=action=>window.__TAURI__.core.invoke("dispatch",{action});
    const {id}=await api({op:"open_link",link:"siyuan://blocks/"+start.ID});
    const {revision}=await api({op:"get",id});
    const {Children:[list,q,s,ref]}=await api({op:"document",id,revision});
    check(list.Children[0].Children[0].TaskListItemChecked && list.Children[0].Properties["custom-task"]==="keep" &&
        list.Children[1].Children[1].ID===next.ID && list.Children[1].Children[1].HeadingLevel===3 &&
        q.Children[1].Children[0].TextMarkType==="strong" && s.Children[2].ID===heading.ID &&
        ref.Children[0].TextMarkBlockRefID===q.Children[2].ID,"native hierarchy, markers and reference");
    el("remove").click();
    await wait("retire cross-range fixture",()=>!el("editor").inert && el("title").value!==fixture.Properties.title);
    const prior=[...el("items").querySelectorAll("button[aria-current]")].find(b=>b.textContent===before);
    if (prior && before!==previous()) {
        prior.click();
        await wait("return after cross-range fixture",()=>!el("editor").inert && previous()===before);
    }
};
