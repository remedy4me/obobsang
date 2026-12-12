import {commands, paletteKey, rank, recents} from "./command-model.js";

import {focusSearch, groupedAction} from "./workspace-ui.js";
const byId=id=>document.getElementById(id);
const exposed=elem=>!!elem && !elem.disabled && !elem.closest("[hidden],[inert],[aria-hidden='true']") &&
    elem.getClientRects().length>0 && getComputedStyle(elem).visibility==="visible";

const available=elem=>exposed(elem) || (elem && !elem.disabled &&
    !elem.closest("[hidden],[inert],[aria-hidden='true']") && groupedAction(elem));

// A dialog gives focus back to the previously active element. Keep the direction
// and offsets too, but never replay them into a replacement field or document.
function capture() {
    const active=document.activeElement, selection=window.getSelection();
    if (active instanceof HTMLInputElement || active instanceof HTMLTextAreaElement) {
        const {selectionStart:a,selectionEnd:b,selectionDirection:d,value}=active;
        return ()=>{
            if (!exposed(active) || active.value!==value) return;
            active.focus({preventScroll:true});
            if (a!==null) active.setSelectionRange(a,b,d||"none");
        };
    }
    const {anchorNode:a,focusNode:b,anchorOffset:start,focusOffset:end}=selection;
    const restore=active?.isContentEditable && a && b && active.contains(a) && active.contains(b);
    return ()=>{
        if (!exposed(active)) return;
        active.focus({preventScroll:true});
        if (restore && active.contains(a) && active.contains(b)) {
            try { selection.setBaseAndExtent(a,start,b,end); } catch { /* document changed */ }
        }
    };
}

export function installCommands({workspace,context,composing,notify}) {
    const toggle=byId("paletteOpen"), box=byId("commandPalette"), input=byId("commandQuery"),
          results=byId("commandOptions"), count=byId("commandCount"), message=byId("commandEmpty");
    const storageKey="obobsang.commands.v1."+workspace;
    let history=[], options=[], cursor=0, snapshot, restore;
    const read=()=>{
        try {
            const ids=recents(JSON.parse(localStorage.getItem(storageKey)));
            history=ids.filter(id=>commands.some(c=>c.id===id));
        } catch { /* keep in-memory history if storage is unavailable */ }
    };
    function remember(id) {
        read();
        history=recents(history,id);
        try { localStorage.setItem(storageKey,JSON.stringify(history)); } catch { /* in memory */ }
    }
    function choose(index,scroll=true) {
        if (!options.length) return;
        const old=results.children[cursor];
        if (old) old.setAttribute("aria-selected","false");
        cursor=(index+options.length)%options.length;
        const row=results.children[cursor];
        row.setAttribute("aria-selected","true");
        input.setAttribute("aria-activedescendant",row.id);
        if (scroll) row.scrollIntoView({block:"nearest"});
    }
    function draw() {
        options=rank(commands.filter(({id})=>available(byId(id))),input.value,history);
        const fragment=document.createDocumentFragment();
        options.forEach(({id,label,shortcut},i)=>{
            const row=document.createElement("div");
            row.setAttribute("role","option");
            row.setAttribute("aria-selected","false");
            row.id="command-"+id;
            row.dataset.index=String(i);
            const name=document.createElement("span");
            name.textContent=label;
            row.append(name);
            if (!input.value && history.includes(id)) {
                const recent=document.createElement("small");
                recent.textContent="最近";
                row.append(recent);
            }
            if (shortcut) {
                const key=document.createElement("kbd");
                key.textContent=(/Mac/.test(navigator.platform)?"⌘ + ":"Ctrl + ")+shortcut;
                row.append(key);
            }
            fragment.append(row);
        });
        results.replaceChildren(fragment);
        input.removeAttribute("aria-activedescendant");
        message.hidden=options.length>0;
        count.textContent=options.length+" 个命令";
        results.scrollTop=0;
        choose(0,false);
    }
    function open() {
        if (composing() || document.querySelector("dialog[open]")) return;
        read();
        restore=capture();
        snapshot=context();
        input.value="";
        box.showModal();
        input.focus();
        draw();
    }
    function close(command) {
        if (!box.open) return;
        box.close();
        input.value="";
        options=[];
        results.replaceChildren();
        const pending=restore;
        restore=null;
        if (snapshot!==context() || document.querySelector("dialog[open]")) {
            if (command) notify("当前笔记已切换，请重新选择命令。");
            return;
        }
        pending?.();
        if (!command) return;
        const target=byId(command.id);
        if (!available(target) || composing() || snapshot!==context() || document.querySelector("dialog[open]")) {
            notify("此命令当前不可用。");
            return;
        }
        remember(command.id);
        if (command.id==="search") {
            focusSearch();
            target.select();
        } else target.click();
    }
    // A mouse invocation should preserve the editor's selection just like Alt+Shift+P.
    toggle.addEventListener("mousedown",ev=>ev.preventDefault());
    toggle.onclick=open;
    byId("commandCancel").onclick=()=>close();
    box.addEventListener("cancel",ev=>{ev.preventDefault();close();});
    box.addEventListener("click",ev=>{
        if (ev.target!==box) return;
        const r=box.getBoundingClientRect();
        if (ev.clientX<r.left || ev.clientX>r.right || ev.clientY<r.top || ev.clientY>r.bottom) close();
    });
    results.addEventListener("mousedown",ev=>ev.preventDefault());
    results.addEventListener("click",ev=>{
        const row=ev.target.closest("[data-index]");
        if (row && results.contains(row)) close(options[Number(row.dataset.index)]);
    });
    input.addEventListener("input",draw);
    input.addEventListener("keydown",ev=>{
        if (ev.isComposing || ev.keyCode===229 || ev.altKey || ev.metaKey || ev.ctrlKey) return;
        const {key}=ev;
        if (key==="Enter") {
            ev.preventDefault();
            if (!ev.repeat && options[cursor]) close(options[cursor]);
        } else if (key==="ArrowDown" || key==="ArrowUp") {
            ev.preventDefault();
            choose(cursor+(key==="ArrowDown"?1:-1));
        }
    });
    document.addEventListener("keydown",ev=>{
        if (paletteKey(ev) && !composing() && !document.querySelector("dialog[open]")) {
            ev.preventDefault();
            open();
        }
    });
}
