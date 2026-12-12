// Exercise real IPC and the same pointer handlers used for drag-and-drop in
// WebKit. This runs on the detached author database in the temporary guide.
window.runVisualSmoke = async (el,input,wait) => {
    const resource = () => [...el("versions").querySelectorAll("button")]
        .find(b=>b.textContent.includes("20240208155809-en6nazm"));
    const check = (ok,label) => {
        if (!ok) throw Error("AV visual "+label+" / "+(el("visualError")?.textContent||el("tableError").textContent));
    };
    const host = el("galleryCards");
    const ready = () => el("database").open && !el("database").inert;
    const select = (id,value) => {
        const box = el(id);
        box.value = value;
        check(box.value===value,"missing "+id+" = "+value);
        box.dispatchEvent(new Event("change"));
    };
    async function open() {
        resource().click();
        await wait("open authors",ready);
    }
    async function close() {
        el("tableClose").click();
        await wait("close authors",()=>!el("database").open && !el("editor").inert);
    }
    async function submit(id="visualApply") {
        check(el(id) && !el(id).disabled,"disabled "+id);
        el(id).click();
        await wait("save visual",()=>!el("visualApply") || el("visualError").textContent);
        check(!el("visualApply") && ready() && !el("tableError").textContent,"save "+id);
    }
    async function create(kind,name,field) {
        el("tableVisualNew").click();
        check(el("visualKind"),"new layout");
        select("visualKind",kind);
        select("visualBinding","");
        input("visualName",name);
        input("visualNewField",field);
        await submit();
        check(host.dataset.kind===kind,"kind "+kind);
        return el("tableView").value;
    }
    async function switchTo(id) {
        select("tableView",id);
        await wait("switch visual",()=>ready() && el("tableView").value===id);
    }
    const lane = name=>[...host.querySelectorAll(".av-lane")].find(l=>l.querySelector("strong").textContent===name);
    const card = name=>lane(name).querySelector(".gallery-card");
    el("resources").click();
    await wait("visual resources",()=>el("dialog").open && resource());
    await open();
    const original = el("tableView").value;
    const board = await create("kanban","项目看板","阶段");
    check(lane("未设置").querySelectorAll(".gallery-card").length>=3,"unassigned authors");
    lane("待办").querySelector(".av-add").click();
    input("visualTitle","联测任务");
    await submit();
    check(card("待办")?.textContent.includes("联测任务"),"add card");
    const id = card("待办").dataset.row;
    card("待办").click();
    select("visualDestination",lane("进行中").dataset.group);
    await submit("visualMove");
    check(card("进行中")?.dataset.row===id && !card("待办"),"keyboard move");

    const target = lane("待办");
    target.scrollIntoView({block:"start",inline:"start"});
    const grip = card("进行中").querySelector(".av-grip");
    const pointer = (name,el,x,y) => el.dispatchEvent(new PointerEvent(name,{
        pointerId:71,isPrimary:true,pointerType:"mouse",clientX:x,clientY:y,button:0,bubbles:true
    }));
    const rect = target.getBoundingClientRect();
    const y = Math.max(rect.top,host.getBoundingClientRect().top) + 50;
    pointer("pointerdown",grip,rect.left+rect.width+70,y);
    pointer("pointermove",window,rect.left+88,y);
    check(target.classList.contains("drop-zone"),"pointer destination");
    pointer("pointerup",window,rect.left+88,y);
    await wait("pointer move",()=>ready() && card("待办")?.dataset.row===id);
    lane("待办").querySelector(".av-fold").click();
    await wait("fold lane",()=>ready() && lane("待办").classList.contains("folded"));
    el("tableVisualSettings").click();
    input("visualWidth","310");
    el("visualFill").click();
    await submit();
    check(host.style.getPropertyValue("--card-width")==="310px","saved width");
    await close();
    await open();
    check(el("tableView").value===board && lane("待办").classList.contains("folded"),"reopened board");
    lane("待办").querySelector(".av-fold").click();
    await wait("expand lane",()=>ready() && card("待办")?.dataset.row===id);

    const calendar = await create("calendar","里程碑","排期");
    const today = () => host.querySelector(".av-day.is-today");
    el("visualTools").querySelector(".av-week").click();
    check(host.querySelectorAll(".av-day").length===7,"week");
    today().querySelector(".av-add").click();
    input("visualTitle","联测日程");
    await submit();
    const event = today().querySelector(".av-event-open");
    check(event?.textContent.includes("联测日程"),"add event");
    event.click();
    document.querySelector(".visual-fields .av-date").click();
    await wait("calendar date editor",()=>el("avDateDialog")?.open);
    const day = host.querySelector(".av-day:not(.is-today)").dataset.date;
    input("avDateStart",day);
    el("avDateApply").click();
    await wait("calendar date applied",()=> !el("avDateDialog"));
    await submit();
    const scheduled = () => host.querySelector('[data-date="'+day+'"] .av-event-open');
    check(!today().querySelector(".av-event-open") && scheduled()?.textContent.includes("联测日程"),"reschedule");
    await switchTo(board);
    check(card("待办").dataset.row===id,"switch board");
    await switchTo(calendar);
    check(host.querySelectorAll(".av-day").length===7,"remember week within editor");
    check(scheduled()?.textContent.includes("联测日程"),"reopen calendar");
    await switchTo(original);
    check(!el("tableScroll").hidden && host.hidden,"back to table");
    await close();
    el("cancel").click();
    await wait("close visual resources",()=>!el("dialog").open && !el("editor").inert);
};
