import {DockState, position, shortcut} from "./dock-state.js";

const paths = {
    back:"M14 5 7 12l7 7", forward:"m10 5 7 7-7 7", close:"M6 6l12 12M6 18 18 6",
    list:"m6 9 6 6 6-6", page:"M6 3h8l4 4v14H6zM14 3v5h4M9 12h6M9 16h4"
};

function icon(name) {
    const svg=document.createElementNS("http://www.w3.org/2000/svg","svg");
    svg.setAttribute("viewBox","0 0 24 24");
    svg.setAttribute("aria-hidden","true");
    const path=document.createElementNS(svg.namespaceURI,"path");
    path.setAttribute("d",paths[name]);
    svg.append(path);
    return svg;
}

function button(name,label) {
    const el=document.createElement("button");
    el.type="button";
    el.title=label;
    el.setAttribute("aria-label",label);
    el.append(icon(name));
    return el;
}

export function documentDock({api,books,current,area,changed,composing,transition,open,notify,cancelSearch}) {
    const root=document.getElementById("documentDock");
    const back=button("back","后退 · Alt + ←"), forward=button("forward","前进 · Alt + →");
    back.id="dockBack";
    forward.id="dockForward";
    const list=document.createElement("div");
    list.id="dockTabs";
    list.setAttribute("role","tablist");
    list.setAttribute("aria-label","已打开文档");
    const more=document.createElement("label");
    more.id="dockMore";
    const picker=document.createElement("select");
    picker.id="dockPicker";
    picker.setAttribute("aria-label","切换已打开文档");
    more.append(icon("list"),picker);
    root.append(back,forward,list,more);
    const state=new DockState();
    const capture=()=>position(current(),area());
    const activeTab=()=>list.querySelector('[aria-selected="true"]');
    const modal=()=>document.querySelector("dialog[open]");
    let pending=false, nativeIME=false;
    const editor=document.getElementById("editor");
    editor.addEventListener("compositionstart",()=>{nativeIME=true;});
    editor.addEventListener("compositionend",()=>{nativeIME=false;});
    root.addEventListener("mousedown",event=>{
        if (nativeIME || composing()) event.preventDefault();
    });

    function controls() {
        back.disabled=!state.back.length;
        forward.disabled=!state.forward.length;
    }
    function mark() {
        const tab=activeTab();
        if (tab) {
            const unsaved=changed();
            tab.closest(".dock-item").classList.toggle("draft",unsaved);
            tab.setAttribute("aria-label",tab.title+(unsaved?" · 有未保存的修改":""));
        }
    }
    function render(reveal=false) {
        const focus=list.contains(document.activeElement);
        const before=list.scrollLeft;
        root.hidden=!state.tabs.length;
        controls();
        list.replaceChildren();
        picker.replaceChildren();
        const names=new Map(books().map(book=>[book.id,book.name]));
        const counts=new Map();
        for (const tab of state.tabs) counts.set(tab.title,(counts.get(tab.title)||0)+1);
        for (const [index,tab] of state.tabs.entries()) {
            const item=document.createElement("div");
            item.className="dock-item";
            item.setAttribute("role","presentation");
            item.dataset.id=String(tab.id);
            const title=tab.title || "无标题";
            const book=names.get(tab.book) || "笔记本不可用";
            const label=title+" · "+book;
            const trigger=button("page",label);
            trigger.setAttribute("role","tab");
            trigger.setAttribute("aria-controls","editor");
            const active=tab.id===state.active;
            trigger.setAttribute("aria-selected",String(active));
            trigger.tabIndex=active || (state.active===null && !index) ? 0 : -1;
            const caption=document.createElement("span");
            caption.textContent=counts.get(tab.title)>1 ? label : title;
            trigger.append(caption);
            trigger.onclick=()=>navigate({id:tab.id});
            trigger.onkeydown=e=>{
                const key=e.key;
                if (e.altKey || e.ctrlKey || e.metaKey || e.shiftKey || e.isComposing) return;
                if (key==="Delete") navigate({close:tab.id});
                else if (key==="Home") navigate({id:state.tabs[0].id});
                else if (key==="End") navigate({id:state.tabs.at(-1).id});
                else if (key==="ArrowLeft" || key==="ArrowRight") {
                    const i=(index+(key==="ArrowLeft"?-1:1)+state.tabs.length)%state.tabs.length;
                    navigate({id:state.tabs[i].id});
                } else return;
                e.preventDefault();
            };
            const close=button("close","关闭「"+title+"」 · Ctrl / ⌘ + W");
            close.className="dock-close";
            close.tabIndex=-1;
            close.onclick=()=>navigate({close:tab.id});
            item.onmousedown=e=>{ if (e.button===1) e.preventDefault(); };
            item.onauxclick=e=>{
                if (e.button===1) { e.preventDefault(); navigate({close:tab.id}); }
            };
            if (active) item.classList.add("active");
            item.append(trigger,close);
            list.append(item);
            picker.add(new Option((index+1)+"　"+label,String(tab.id)));
        }
        picker.value=String(state.active ?? "");
        more.title="全部标签 · "+state.tabs.length+" / 32";
        mark();
        list.scrollLeft=before;
        if (reveal || focus) activeTab()?.parentElement.scrollIntoView({inline:"nearest",block:"nearest"});
        if (focus) (activeTab() || list.querySelector('[role="tab"]'))?.focus({preventScroll:true});
    }

    async function reconcile(only) {
        const ids=only ? state.snapshot().filter(id=>id===only) : state.snapshot();
        if (!ids.length) return;
        try {
            const heads=await api("tab_heads",{ids});
            state.reconcile(ids,heads,changed() || nativeIME || composing());
            render();
        } catch(error) {
            // A failed visual refresh cannot turn an already committed write
            // into a retry. Activation independently reloads the full note.
            notify("文档标签刷新失败。"+String(error));
        }
    }

    async function navigate(action) {
        if (pending || modal()) return;
        if (nativeIME || composing()) return notify("请先完成输入法选字。");
        if (action.close && action.close!==state.active) {
            state.forget(action.close);
            render();
            return;
        }
        if (action.id && action.id===state.active) return;
        if (action.travel && !state[action.travel].length) return;
        pending=true;
        cancelSearch();
        root.setAttribute("aria-busy","true");
        try {
            await transition(async()=>{
                if (modal() || (action.close && action.close!==state.active)) return;
                const id=action.close ? state.neighbor(action.close) :
                    action.travel ? state[action.travel].at(-1)?.id :
                    action.step ? state.adjacent(action.step) : action.id;
                if (!id) {
                    if (action.close) await open(null,action);
                    return;
                }
                const tab=state.find(id);
                if (!tab || (id===state.active && !action.travel)) return;
                // Never serve a cached body. Recheck trash, book and revision
                // even if a sibling window's broadcast was missed.
                let next;
                try { next=await api("get",{id}); }
                catch(error) {
                    await reconcile();
                    if (!state.find(id)) return notify("目标文档已不可用，请检查笔记本和回收站。");
                    throw error;
                }
                if (next.trash) {
                    state.forget(id);
                    render();
                    return notify("目标文档已移到回收站。");
                }
                await open(next,action,tab.scope);
            });
        } finally {
            pending=false;
            root.setAttribute("aria-busy","false");
            picker.value=String(state.active ?? "");
        }
    }

    back.onclick=()=>navigate({travel:"back"});
    forward.onclick=()=>navigate({travel:"forward"});
    picker.onchange=()=>navigate({id:Number(picker.value)});
    list.onwheel=event=>{
        if (event.ctrlKey || event.metaKey || !event.deltaY || event.deltaX || list.scrollWidth<=list.clientWidth) return;
        event.preventDefault();
        list.scrollLeft+=event.deltaY*(event.deltaMode===1 ? 20 : 1);
    };
    document.addEventListener("keydown",event=>{
        if (!(event.altKey || event.ctrlKey || event.metaKey) || modal()) return;
        const action=shortcut(event,state);
        if (!action) return;
        event.preventDefault();
        if (!nativeIME && !composing()) navigate(action);
    });

    return {capture,mark,reconcile,
        arrive(note,from,route) {
            const restore=state.arrive(note,from,route);
            render(true);
            return restore;
        },
        restore(pos) {
            if (!pos) return;
            const el=area();
            if (pos.start!=null && el.setSelectionRange) el.setSelectionRange(pos.start,pos.end,pos.direction);
            el.scrollTop=pos.top;
        },
        jump(from) {state.jump(from,capture()); controls();},
        scope(book,tree) {
            const tab=state.find(state.active);
            if (tab && (!book || tab.book===book)) tab.scope={book,tree};
        },
        saved() { if (state.saved(current())) render(); else mark(); }
    };
}
