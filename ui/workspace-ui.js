// Keep actual controls and their handlers in a single place. Only grouping changes.
const $ = id => document.getElementById(id);
const icons = {
    navigation:"M3 4h18v16H3zM9 4v16",
    more:"M5 12h.1M12 12h.1M19 12h.1",
    tools:"M4 7h6m4 0h6M4 17h11m4 0h1M10 4v6m5 4v6",
    bookmarks:"M6 4h12v17l-6-4-6 4z",
    tags:"M10 3H4v7l10 10 6-6L10 3zM7.6 7.2h.2",
    history:"M3 10a9 9 0 1 1 2 8M3 4v6h6m3-3v6l4 2",
    links:"M9 15l6-6m-3-2 2-2a4 4 0 0 1 6 6l-3 3m-5 3-2 2a4 4 0 0 1-6-6l3-3",
    export:"M12 14V3m-4 4 4-4 4 4M4 12v8h16v-8",
    attach:"M9 12l7-7a3.5 3.5 0 1 1 5 5L11 20a5.3 5.3 0 1 1-7.5-7.5L13 3m4 5-9 9a1.8 1.8 0 0 1-2.5-2.5L13 7",
    liveOpen:"M4 16 16 4l4 4L8 20H4zM13 7l4 4",
    plugins:"M4 4h6a2.5 2.5 0 1 1 5 0h5v6a2.5 2.5 0 1 0 0 5v5H4v-5a2.5 2.5 0 1 0 0-5z",
    appearance:"M12 3a9 9 0 1 0 0 18 2 2 0 0 0 2-3c-1-2 0-3 2-3h2a3 3 0 0 0 3-3 9 9 0 0 0-9-9M7 11h.1M10 7h.1M15 8h.1",
    daily:"M4 5h16v15H4zM8 3v4m8-4v4M4 10h16m-12 5h4",
    deepSearch:"M17 10a7 7 0 1 1-14 0 7 7 0 1 1 14 0Zm-2 5 6 6",
};
function icon(key) {
    const ns = "http://www.w3.org/2000/svg";
    const svg = document.createElementNS(ns,"svg"), line = document.createElementNS(ns,"path");
    svg.setAttribute("viewBox","0 0 24 24");
    svg.setAttribute("aria-hidden","true");
    svg.classList.add("workIcon");
    line.setAttribute("d",icons[key]);
    if (key==="more") line.setAttribute("stroke-width",3.5);
    svg.append(line);
    return svg;
}
function control(id,label,key,showLabel) {
    const trigger=document.createElement("button");
    trigger.id=id;
    trigger.type="button";
    trigger.title=label;
    trigger.setAttribute("aria-label",label);
    trigger.className="workControl";
    trigger.append(icon(key));
    if (showLabel) trigger.append(showLabel);
    return trigger;
}
function expandSide(show) {
    document.body.classList.toggle("noSidebar",!show);
    const toggle=$("sidebarToggle");
    toggle.setAttribute("aria-expanded",String(show));
    toggle.title=(show ? "收起" : "展开")+"侧栏  Alt + Shift + B";
}
export function focusSearch() {
    expandSide(true);
    $("search").focus();
}
// A collapsed group should not remove its supported commands from the palette.
// The caller still checks the actual element, including hidden/inert parents.
export function groupedAction(element) {
    const menu=element.closest(".workMenu");
    if (menu && !menu.classList.contains("open")) {
        element=$(menu.getAttribute("aria-labelledby"));
        if (element.hidden) return false;
        if (element.getClientRects().length) return true;
    }
    return !!element.closest("body.noSidebar #workspaceSidebar");
}

let active;
function dismiss(focus=false) {
    if (!active) return;
    const {menu,trigger}=active;
    active=undefined;
    menu.classList.remove("open");
    trigger.setAttribute("aria-expanded","false");
    if (focus && trigger.isConnected) trigger.focus({preventScroll:true});
}
function position() {
    if (!active) return;
    const {menu,trigger}=active;
    const box=trigger.getBoundingClientRect();
    if (!box.width || !box.height) return dismiss();
    const gap=5,pad=8;
    const left=Math.max(pad,Math.min(box.right-menu.offsetWidth,innerWidth-menu.offsetWidth-pad));
    const above=box.top-gap-menu.offsetHeight;
    const top=box.bottom+gap+menu.offsetHeight<=innerHeight-pad ? box.bottom+gap : Math.max(pad,above);
    menu.style.left=left+"px";
    menu.style.top=top+"px";
}
function group(id,label,where,items,key="more",text) {
    const trigger=control(id,label,key,text);
    const menu=document.createElement("div");
    menu.id=id+"List";
    menu.className="workMenu";
    menu.setAttribute("role","menu");
    menu.setAttribute("aria-labelledby",id);
    trigger.setAttribute("aria-controls",menu.id);
    trigger.setAttribute("aria-haspopup","menu");
    trigger.setAttribute("aria-expanded","false");
    for (const item of items.map($)) {
        item.setAttribute("role","menuitem");
        item.tabIndex=-1;
        menu.append(item);
    }
    where.append(trigger,menu);
    const choices=()=>Array.from(menu.children).filter(item=>!item.hidden && !item.disabled);
    const refresh=()=>{
        trigger.hidden=!Array.from(menu.children).some(item=>!item.hidden);
        trigger.disabled=!choices().length;
        if (active?.menu===menu) {
            if (trigger.disabled || !menu.contains(document.activeElement) || !choices().includes(document.activeElement))
                dismiss(true);
            else position();
        }
    };
    new MutationObserver(refresh).observe(menu,{subtree:true,attributes:true,attributeFilter:["hidden","disabled"]});
    refresh();
    function open(last=false) {
        if (active?.menu===menu) return dismiss(true);
        dismiss();
        const list=choices();
        if (!list.length) return;
        active={menu,trigger};
        trigger.setAttribute("aria-expanded","true");
        menu.classList.add("open");
        position();
        list.at(last?-1:0)?.focus({preventScroll:true});
    }
    trigger.onclick=()=>open();
    trigger.onkeydown=e=>{
        if (e.key==="ArrowDown" || e.key==="ArrowUp") {
            e.preventDefault();
            open(e.key==="ArrowUp");
        }
    };
    menu.addEventListener("click",e=>{if(e.target.closest("button")) dismiss(true);},true);
    menu.onkeydown=e=>{
        if (e.isComposing) return;
        const list=choices(), i=list.indexOf(document.activeElement);
        const jump={Home:0,End:list.length-1,ArrowUp:(i-1+list.length)%list.length,ArrowDown:(i+1)%list.length};
        if (e.key==="Tab") return dismiss(true);
        if (e.key==="Escape") dismiss(true);
        else if (Object.hasOwn(jump,e.key)) list[jump[e.key]]?.focus();
        else return;
        e.preventDefault();
        e.stopPropagation();
    };
}

export function installWorkspaceUi() {
    const sidebar=document.querySelector("body>aside");
    sidebar.id="workspaceSidebar";
    const toggle=control("sidebarToggle","切换侧栏","navigation");
    toggle.setAttribute("aria-controls",sidebar.id);
    toggle.setAttribute("aria-keyshortcuts","Alt+Shift+B");
    $("paletteOpen").before(toggle);
    expandSide(true);
    toggle.onclick=()=>expandSide(document.body.classList.contains("noSidebar"));
    const metadata=$("meta").parentElement, edit=metadata.lastElementChild;
    metadata.classList.add("documentInfo");
    edit.classList.add("documentTools");
    group("noteMore","更多文档操作",$("actions"),["pop","duplicate","graph","original","remove"]);
    group("editMore","文档工具",edit,["blocks","attributes","editTitle","insertDatabase","flatten","sy"],"tools","工具");
    group("spaceMore","工作空间工具",$("markerTools"),["templates","cards","manageTags","repository","backup"],"more","更多");
    $("dataTools").hidden=true;
    const search=$("search").parentElement;
    search.classList.add("searchRow");
    $("new").after(search);
    for (const id of ["appearance","plugins","deepSearch","daily","bookmarks","tags","history","links","export","liveOpen","attach"]) {
        const target=$(id);
        target.classList.add("workControl");
        if (!target.title) target.title=target.textContent;
        target.prepend(icon(id));
        if (["appearance","plugins","deepSearch"].includes(id)) {
            target.setAttribute("aria-label",target.textContent);
            target.classList.add("workIconOnly");
        }
    }
    const strip=$("liveTools"), structure=$("liveStructureTools");
    if (strip && structure?.parentElement===strip) {
        const line=document.createElement("div");
        line.className="formatLine";
        line.append(...Array.from(strip.children).filter(item=>item!==structure));
        strip.prepend(line);
    }
    document.addEventListener("pointerdown",e=>{
        if (active && !active.trigger.contains(e.target) && !active.menu.contains(e.target)) dismiss();
    },true);
    document.addEventListener("focusin",e=>{
        if (active && !active.menu.contains(e.target) && !active.trigger.contains(e.target)) dismiss();
    });
    document.addEventListener("keydown",e=>{
        if (e.defaultPrevented || e.isComposing || document.querySelector("dialog[open]")) return;
        if (e.altKey && e.shiftKey && !e.ctrlKey && !e.metaKey && e.code==="KeyB") {
            e.preventDefault();
            dismiss();
            toggle.click();
            toggle.focus({preventScroll:true});
        }
    });
    window.addEventListener("resize",position);
    document.addEventListener("scroll",e=>{if(active && !active.menu.contains(e.target)) position();},true);
    const title=$("title");
    function fit() {
        if (title.hidden || !title.clientWidth) return;
        const scroll=title.scrollTop;
        title.style.height="0";
        title.style.height=title.scrollHeight+"px";
        title.scrollTop=scroll;
        title.title=title.value;
        $("meta").title=$("meta").textContent;
    }
    new ResizeObserver(fit).observe(metadata);
    new MutationObserver(fit).observe($("meta"),{childList:true,characterData:true,subtree:true});
    title.addEventListener("input",e=>{
        if (!e.isComposing && /[\n\r]/.test(title.value)) {
            const at=title.selectionStart;
            const head=title.value.slice(0,at).replace(/[\n\r]/g,"");
            title.value=title.value.replace(/[\n\r]/g,"");
            title.setSelectionRange(head.length,head.length);
        }
        fit();
    });
    title.addEventListener("beforeinput",e=>{
        if (!e.isComposing && ["insertLineBreak","insertParagraph"].includes(e.inputType)) e.preventDefault();
    });
}
