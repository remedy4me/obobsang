import {sourceEditor} from "./live-source.js";
import {slashTrigger} from "./live-slash.js";
import {openSlashMenu} from "./live-slash-menu.js";
import {objectValue,selectedText,trigger} from "./live-object.js";
import {openPicker} from "./live-picker.js";
import {readRange,replaceRange,transfer} from "./live-transfer.js";
import {continuous} from "./live-continuity.js";
import {context} from "./live-outline.js";
import {point} from "./live-model.js";
import {collectRows, prepare, session} from "./live-session.js";
import {atEdge,capture,clickPoint,paint,patch,place,read,step} from "./live-dom.js";

const $ = id => document.getElementById(id);
const shortcuts = {b:"strong",i:"em",u:"u"};
const interactive = "button,a,input,textarea,select,video,audio,[contenteditable=false]";

export function liveEditor({api,note,changed,notify,finish,replay,reload}) {
    const reader = $("reader"), open = $("liveOpen"), tools = $("liveTools");
    const undo = $("liveUndo"), redo = $("liveRedo");
    let model, current, composition, hosts, atoms, outline, lastPoint;
    let history = [], future = [], known, armed, generation = 0;
    const styles = [...tools.querySelectorAll("[data-style]")];
    const active = () => current && !current.source && !reader.closest("[inert]") && !document.querySelector("dialog[open]");
    let selecting=false, view;
    const selection=()=>readRange(model,hosts);
    const clipboard=transfer({api,reader,notify,active,selection,get:()=>({model,current,composition,generation})});
    function bindHost(row) {
        row.host.dataset.liveLine="";
        hosts.set(row.host,row);
    }
    const source=sourceEditor({
        render:raw=>view.makeScope(raw),bind:bindHost,reschedule:changed,notify,
        open:row=>{
            if (!composition && !selecting && !reader.closest("[inert]") && source.valid() && model?.rows.includes(row))
                activate(row);
        },
        change:(row,before,text,language,after)=>{
            if (row===current) model.source(row,before,text,language,after);
        },
        exit:finish,history:back=>safe(()=>historyStep(back)),
        move:down=>{
            if (!source.valid()) return;
            const next=model.rows[model.rows.indexOf(current)+(down?1:-1)];
            if (next) activate(next,down?0:prepare(next).runs.at(-1).end);
        }
    });
    const structure=$("liveStructure"), options=$("liveStructureTools");
    const actions=[...options.querySelectorAll("[data-outline]")];
    function layoutMenu(show) {
        structure.disabled=selecting || current?.type!=="NodeParagraph";
        options.hidden=!show || structure.disabled;
        structure.setAttribute("aria-expanded",String(!options.hidden));
        if (options.hidden) return;
        const where=context(current);
        for (const button of actions) {
            const op=button.dataset.outline;
            if (op==="outdent") {
                button.hidden=where==="plain";
                button.textContent=where==="item" ? "提级或退出列表" : "退出引述";
            } else button.hidden=op==="indent" ? where!=="item" : where==="item";
        }
    }
    structure.onclick=()=>{ if(active() && !composition) layoutMenu(options.hidden); };
    for (const button of actions) button.onclick=()=>safe(()=>{
        if (!active() || selecting || composition || button.hidden) return;
        const sel=read(current);
        model.structure(current,sel,button.dataset.outline);
        layoutMenu(false);
    });
    function blockCommand(prefix="",sel=read(current)) {
        if (!active() || composition || selecting) return;
        const row=current, version=generation, id=note().id;
        if (sel.start!==sel.end || row.hiddenHeading || !row.id && !row.created)
            throw Error("请在未折叠的普通段落或标题中放置光标。");
        clipboard.cancel();
        armed=null;
        layoutMenu(false);
        openSlashMenu({row,prefix,
            apply:(action,fields)=>{
                if (note()?.id!==id || version!==generation || row!==current || composition || reader.closest("[inert]"))
                    throw Error("正文已变化，请保留输入后重新选择。");
                if (action==="literal") model.type(row,sel,fields.text);
                else model.slash(row,sel,action,fields);
            },
            resume:done=>{
                if (row!==current || note()?.id!==id || composition || reader.closest("[inert]")) return;
                if (done) activate(row,lastPoint.offset,lastPoint.bias);
                else if (version===generation) place(row,sel.start,sel.bias);
            }
        });
    }
    $("liveSlash").onclick=()=>safe(()=>blockCommand());
    function openMark(kind,sel,part,typed=false) {
        if (!active() || composition || selecting) return;
        const row=current, version=generation, id=note().id;
        sel??=read(row);
        const old=part && objectValue(part);
        if (part && !old) throw Error("带属性或组合样式的对象暂不支持修改。");
        const seed=old || typed ? "" : selectedText(row,sel);
        if (seed.includes("\n")) throw Error("请选择单行文字。");
        clipboard.cancel();
        armed=null;
        openPicker({api,origin:{note:id,source:row.id||""},kind,old,seed,jump:view.jump,renderMark:view.renderMark,
            apply:value=>{
                if (note()?.id!==id || version!==generation || row!==current || composition || reader.closest("[inert]"))
                    throw Error("正文已变化，请重新选择。");
                model.object(row,sel,value,part);
            },
            resume:saved=>{
                if (row!==current || note()?.id!==id || composition || reader.closest("[inert]")) return;
                if (saved) activate(row,lastPoint.offset,lastPoint.bias);
                else if (version===generation) place(row,typed?sel.end:sel.start,sel.bias,sel.end);
            }
        });
    }
    const objectButtons=[...tools.querySelectorAll("[data-insert-object]")];
    for (const button of objectButtons) button.onclick=()=>safe(()=>openMark(button.dataset.insertObject));
    function editableMark(event) {
        if (!active() || selecting || composition || event.ctrlKey || event.metaKey || event.altKey || event.shiftKey) return;
        const row=hosts.get(event.target.closest("[data-live-line]"));
        if (!row || event.target===row.host) return;
        const token=event.target.closest(".liveToken[data-object]");
        // The reader keeps one DOM node per native child until first paint.
        const part=row.painted ? token && row.runs.find(p=>p.atomic && p.index===Number(token.dataset.liveRun)) :
            prepare(row).runs.find(p=>p.atomic && row.host.childNodes[p.index]?.contains(event.target));
        const value=objectValue(part);
        if (value) return {row,part,value};
    }
    reader.addEventListener("click",event=>{
        const mark=editableMark(event);
        if (!mark) return;
        const {row,part,value}=mark;
        event.preventDefault();
        event.stopPropagation();
        safe(()=>{
            activate(row,part.start);
            openMark(value.kind,{start:part.start,end:part.start},part);
        });
    },true);
    function rangeMode(on) {
        selecting=on;
        $("liveSlash").disabled=on;
        for (const button of objectButtons) button.disabled=on;
        layoutMenu(false);
        reader.classList.toggle("liveSelecting",on);
        $("liveReplace").hidden=!on;
        $("liveSelect").setAttribute("aria-pressed",String(on));
        $("liveSelect").textContent=on ? "返回输入" : "跨段选择";
        if (!on) {
            reader.removeAttribute("tabindex");
            return;
        }
        armed=null;
        current.host.removeAttribute("contenteditable");
        reader.tabIndex=0;
        reader.focus({preventScroll:true});
        getSelection().removeAllRanges();
        notify("可跨列表和引述拖选。跨层剪切保留空段，替换按行对应，Esc 返回输入。");
    }
    function resume() {
        let row=current, offset=lastPoint?.offset ?? 0;
        try {
            const range=selection();
            const raw=getSelection(), boundary=raw.getRangeAt(0);
            const reverse=raw.focusNode===boundary.startContainer && raw.focusOffset===boundary.startOffset;
            row=reverse ? range.rows[0] : range.rows.at(-1);
            offset=reverse ? range.sel.start : range.sel.end;
        } catch { /* No range yet. Keep the previous caret. */ }
        activate(row,offset);
    }
    $("liveSelect").onclick=()=>{
        if (!active() || composition) return;
        if (selecting) safe(resume);
        else rangeMode(true);
    };
    $("liveReplace").onclick=()=>safe(()=>{
        if (!selecting || !active() || composition) return;
        const {rows,sel}=selection();
        if (rows.length===1 && sel.start===sel.end) throw Error("请先拖选要替换的文字。");
        clipboard.cancel();
        const original=model, version=generation;
        replaceRange(rows,value=>{
            if (model!==original || generation!==version || !selecting || reader.closest("[inert]"))
                throw Error("选区已变化，请保留输入的文字并重新选择。");
            model.textRange(rows,sel,value);
        },()=>{ if (current && !selecting) activate(current,lastPoint?.offset,lastPoint?.bias); });
    });
    function buttons() {
        undo.disabled = !model?.dirty && !history.length;
        redo.disabled = !model?.redo && (!future.length || model?.dirty);
        open.hidden = !model || !!current;
        tools.hidden = !current;
        tools.toggleAttribute("data-source",!!current?.source);
    }
    function clearHistory() {
        history = [];
        future = [];
        known = null;
        buttons();
    }
    function off() {
        if (selecting) rangeMode(false);
        clipboard.cancel();
        armed = null;
        if (current?.source) source.leave();
        else {
            current?.host.removeAttribute("contenteditable");
            current?.host.removeAttribute("role");
            current?.host.removeAttribute("aria-multiline");
        }
        current = null;
        layoutMenu(false);
    }
    function stop() {
        off();
        clipboard.reset();
        buttons();
    }
    function reset() {
        generation++;
        stop();
        model = hosts = atoms = outline = lastPoint = composition = view = null;
        clearHistory();
        $("liveFailure").hidden = true;
    }
    function activate(row,offset=0,bias) {
        if (!row || composition || source.composing) return;
        prepare(row);
        if (row.source) {
            if (row!==current || selecting) {
                off();
                current=row;
                buttons();
            }
            source.activate(row,offset,bias);
            lastPoint={path:row.path,offset,bias};
            return;
        }
        if (row !== current || selecting) {
            off();
            capture(row,atoms);
            if (!row.painted) paint(row,atoms);
            current = row;
            layoutMenu(false);
            row.host.setAttribute("contenteditable","true");
            row.host.setAttribute("role","textbox");
            row.host.setAttribute("aria-multiline","true");
            row.host.spellcheck = false;
            buttons();
        }
        // A replacement dialog temporarily makes the editor inert. Restore
        // its caret after close, once WebKit can focus the new host.
        if (!$("liveReplacement")?.open && !$("liveObjectDialog")?.open && !$("liveSlashDialog")?.open) place(row,offset,bias);
        lastPoint = {path:row.path,offset,bias};
    }
    function render(from,to,point) {
        for (const {row,nodes} of from) capture(row,atoms,nodes);
        let restructure=false;
        const keep=new Set(to.map(item=>item.row));
        for (const {row} of from) {
            if (keep.has(row)) continue;
            if (row.type==="NodeHeading") restructure=true;
            row.host.remove();
        }
        for (const [i,{row}] of to.entries()) {
            if (row.source) {
                if (row!==current) {
                    source.decorate(row);
                    bindHost(row);
                }
                continue;
            }
            const tag=row.level ? "h"+row.level : "p";
            if (row.host.localName!==tag) {
                if (row===current) off();
                const replacement=document.createElement(tag);
                if (row.id) replacement.dataset.block=row.id;
                row.host.replaceWith(replacement);
                row.host=replacement;
                row.painted=false;
                restructure=true;
            }
            if (i && !row.host.isConnected) {
                to[i-1].row.host.after(row.host);
                if (row.level) restructure=true;
            }
            hosts.set(row.host,row);
            row.host.dataset.liveLine = "";
            for (const part of row.runs) {
                if (part.atomic && !atoms.has(part.node) && part.node.Type==="NodeTextMark")
                    atoms.set(part.node,view.renderMark(part.node));
            }
            if (from[i]?.row === row) patch(row,atoms,from[i].nodes);
            else paint(row,atoms);
            if (row.type === "NodeHeading" && !restructure) outline(row.host);
        }
        if (restructure) view.rebuildHeadings();
        activate(point.row,point.offset,point.bias);
        if (!options.hidden) layoutMenu(true);
    }
    function bind(doc,readerView) {
        reset();
        view=readerView;
        const rows = collectRows(doc,view.hosts);
        if (!rows.length) return;
        hosts = new WeakMap();
        atoms = new WeakMap();
        outline = view.updateHeading;
        for (const row of rows) {
            if (row.source) source.decorate(row);
            bindHost(row);
        }
        model = session(rows,{makeScope:view.makeScope,bindScope:view.bindScope,makeHost:level => document.createElement(level ? "h"+level : "p"),render,changed:() => {
            generation++;
            buttons();
            changed();
        }});
        buttons();
    }

    function safe(fn) {
        try { fn(); }
        catch (e) { notify(e.message || String(e)); }
    }
    function target(event) {
        if (!model || composition || selecting || event.target.closest(interactive)) return;
        return hosts.get(event.target.closest("[data-live-line]"));
    }
    function enter(event) {
        const row = target(event);
        if (!row || row === current) return;
        if (!source.valid()) {event.preventDefault();return;}
        if (row.source) {
            const sel=getSelection();
            if (row.source==="math" && event.target.closest(".formula-display")) return;
            let offset=0;
            if (sel?.focusNode && row.host.contains(sel.focusNode)) {
                const range=document.createRange();
                range.selectNodeContents(row.host);
                range.setEnd(sel.focusNode,sel.focusOffset);
                offset=range.toString().length;
            }
            event.preventDefault();
            return activate(row,offset);
        }
        const pos = clickPoint(row,event);
        event.preventDefault();
        activate(row,pos.offset,pos.bias);
    }
    reader.addEventListener("dblclick",event => { if (!current) safe(() => enter(event)); });
    reader.addEventListener("mousedown",event => {
        if (!event.button && editableMark(event)) event.preventDefault();
        else if (current && !event.button && !event.shiftKey) safe(() => enter(event));
    });
    reader.addEventListener("click",event => {
        if (current && !event.defaultPrevented) safe(() => enter(event));
    });
    open.onclick = () => {
        if (!model) return;
        const box = reader.getBoundingClientRect();
        const first = model.rows.find(row => row.host.getBoundingClientRect().bottom > box.top);
        activate(first ?? model.rows[0]);
    };

    // Retain a native caret while the system input method owns the DOM.
    // Only its final plain candidate is applied to the original model range.
    function owns(event) {
        if (current?.source) return false;
        if (selecting) return !!current && reader.contains(event.target);
        return current && (event.target === current.host ||
            current.host.contains(event.target) && !event.target.closest(interactive));
    }
    reader.addEventListener("compositionstart",event => {
        if (!owns(event)) return;
        if (selecting) return;
        clipboard.cancel();
        composition = {row:current};
        safe(() => { composition.sel = read(current); });
    });
    reader.addEventListener("compositionend",event => {
        if (!composition) return;
        const {row,sel} = composition;
        composition = null;
        paint(row,atoms);
        place(row,sel?.start ?? 0,sel?.bias);
        if (sel && event.data) safe(() => write(sel,event.data));
        // A timer may have expired mid-composition, including cancellation.
        changed();
    });

    function erase(forward,word=false) {
        if (selecting) {
            const {rows,sel}=selection();
            if (rows.length>1 || sel.start!==sel.end) model.textRange(rows,sel,"");
            return;
        }
        const sel = read(current);
        if (sel.start === sel.end) {
            const at = model.rows.indexOf(current);
            if (!forward && !sel.start) return model.combine(model.rows[at-1],current);
            if (forward && sel.start === current.runs.at(-1).end) return model.combine(current,model.rows[at+1]);
            const next = step(current,sel.start,forward);
            if (forward) sel.end = next;
            else sel.start = next;
            if (word) {
                const p = current.runs.find(r => !r.atomic && r.start <= sel.start && r.end >= sel.end);
                if (p && forward) sel.end += p.value.slice(sel.end-p.start).match(/^[\p{L}\p{N}_]*/u)[0].length;
                else if (p) sel.start -= p.value.slice(0,sel.start-p.start).match(/[\p{L}\p{N}_]*$/u)[0].length;
            }
        }
        model.type(current,sel,"");
    }
    function move(key) {
        const sel = read(current);
        if (sel.start !== sel.end) return false;
        const forward = key === "ArrowRight" || key === "ArrowDown";
        const vertical = key === "ArrowUp" || key === "ArrowDown";
        const next = step(current,sel.start,forward);
        if (!vertical && next !== sel.start) {
            place(current,next);
            return true;
        }
        if (vertical && !atEdge(current,forward)) return false;
        const row = model.rows[model.rows.indexOf(current)+(forward ? 1 : -1)];
        if (row) {
            const limit = prepare(row).runs.at(-1).end;
            activate(row,vertical ? Math.min(sel.start,limit) : forward ? 0 : limit);
        }
        return true;
    }
    function extendSelection(down) {
        const raw=getSelection();
        const {rows}=selection();
        const range=raw.getRangeAt(0);
        const reverse=!raw.isCollapsed && raw.anchorNode===range.endContainer && raw.anchorOffset===range.endOffset;
        const anchor=reverse ? rows.at(-1) : rows[0];
        const focus=reverse ? rows[0] : rows.at(-1);
        const a=model.rows.indexOf(anchor), b=model.rows.indexOf(focus)+(down ? 1 : -1);
        const target=model.rows[b];
        if (!target) return;
        if (Math.abs(a-b)>=256) throw Error("一次最多选择 256 段。");
        continuous(model.rows.slice(Math.min(a,b),Math.max(a,b)+1));
        const node=raw.anchorNode, offset=raw.anchorOffset;
        if (!selecting) rangeMode(true);
        // Shrinking back to the anchor paragraph must not select text
        // on the opposite side of the original caret.
        if (a===b) {
            raw.collapse(node,offset);
            return resume();
        }
        raw.setBaseAndExtent(node,offset,target.host,b>a ? target.host.childNodes.length : 0);
        target.host.scrollIntoView({block:"nearest"});
    }
    function changeLevel(level) {
        const {rows,sel}=selecting ? selection() : {rows:[current],sel:read(current)};
        if (!model.levelRange(rows,sel,level)) notify("所选段落已经是这个级别。");
    }
    function typingAt(sel) {
        return armed?.row === current && armed.offset === sel.start && sel.start === sel.end && armed.bias === sel.bias;
    }
    function showStyles(sel) {
        const marks = typingAt(sel) ? armed.marks : point(current.runs,sel.start,sel.bias)?.styles ?? [];
        for (const button of styles) button.setAttribute("aria-pressed",String(marks.includes(button.dataset.style)));
    }
    document.addEventListener("selectionchange",() => {
        if (!current || current.source || composition || document.activeElement !== current.host) return;
        try {
            const sel = read(current);
            if (armed && !typingAt(sel)) armed = null;
            showStyles(sel);
        } catch { /* The selection has left this block. */ }
    });
    function paragraphBreak() {
        const sel=read(current);
        if (!model.structure(current,sel,"enter")) model.type(current,sel,"\n",true);
    }
    function write(sel,value) {
        if (!armed && slashTrigger(current,sel,value)) return blockCommand(value,sel);
        if (value===" " && !armed && model.structure(current,sel,"shortcut")) return;
        const changes = typingAt(sel) ? armed.changes : [];
        armed = null;
        if (!model.type(current,sel,value,false,changes)) return place(current,sel.start+value.length,sel.bias);
        if (changes.length) return;
        const offset=lastPoint.offset;
        const hint=trigger(current,{start:offset,end:offset,bias:lastPoint.bias},value);
        if (hint?.kind==="reference") openMark("reference",hint.sel,null,true);
        else if (hint?.kind==="tag") model.object(current,hint.sel,{kind:"tag",text:hint.text});
    }
    function style(name) {
        if (!current || composition) return;
        if (selecting) {
            const {rows,sel}=selection();
            return model.styleRange(rows,sel,name);
        }
        const sel = read(current);
        if (sel.start === sel.end) {
            const inherited = point(current.runs,sel.start,sel.bias)?.styles ?? [];
            const marks = new Set(typingAt(sel) ? armed.marks : inherited);
            if (name === "clear") marks.clear();
            else if (marks.has(name)) marks.delete(name);
            else marks.add(name);
            const changes = [...new Set([...inherited,...marks])].filter(s => inherited.includes(s) !== marks.has(s));
            armed = {row:current,offset:sel.start,bias:sel.bias,marks:[...marks],changes};
            showStyles(sel);
        } else {
            armed = null;
            model.style(current,sel,name);
            place(current,sel.start,undefined,sel.end);
        }
    }
    function historyStep(back) {
        if (!current || composition || source.composing) return;
        if (model.replay(back)) return;
        if (model.busy || (back ? history.length : future.length && !model.dirty)) replay(back);
    }
    reader.addEventListener("keydown",event => {
        if (!owns(event) || !active() || composition || event.isComposing || event.keyCode === 229) return;
        const key = event.key.toLowerCase(), combo = event.ctrlKey || event.metaKey;
        if (event.altKey) {
            if (!combo && event.shiftKey && ["arrowup","arrowdown"].includes(key)) {
                event.preventDefault();
                event.stopPropagation();
                return safe(()=>extendSelection(key==="arrowdown"));
            }
            const digit=/^Digit[0-6]$/.test(event.code) ? event.code[5] : key;
            if (combo && !event.shiftKey && /^[0-6]$/.test(digit) && !event.getModifierState?.("AltGraph")) {
                event.preventDefault();
                event.stopPropagation();
                return safe(()=>changeLevel(Number(digit)));
            }
            const kind={r:"reference",t:"tag",k:"link",m:"formula"}[/^Key[RTKM]$/.test(event.code)?event.code[3].toLowerCase():key];
            if (combo && (kind || key==="/" || event.code==="Slash") && !selecting && !event.getModifierState?.("AltGraph")) {
                event.preventDefault();
                event.stopPropagation();
                safe(()=>kind ? openMark(kind) : blockCommand());
            }
            return;
        }
        let fn;
        if (combo && (key === "z" || key === "y")) fn = () => historyStep(key === "z" && !event.shiftKey);
        else if (combo && shortcuts[key]) fn = () => style(shortcuts[key]);
        else if (selecting && key==="enter" && !combo) fn=()=>$("liveReplace").click();
        else if (selecting && key==="escape") fn=resume;
        else if (selecting && (key==="backspace" || key==="delete")) fn=()=>erase(false);
        else if (selecting) return;
        else if (combo && key === "a") fn = () => {
            const range = document.createRange();
            range.selectNodeContents(current.host);
            window.getSelection().removeAllRanges();
            window.getSelection().addRange(range);
        };
        else if (key === "escape" || key === "enter" && combo) fn = finish;
        else if (combo && !event.shiftKey && key==="l") fn=()=>model.structure(current,read(current),"task");
        else if (key==="tab" && !combo && (context(current)==="item" || event.shiftKey && context(current)==="quote"))
            fn=()=>model.structure(current,read(current),event.shiftKey?"outdent":"indent");
        else if (key==="enter") fn=event.shiftKey ? ()=>model.type(current,read(current),"\n") : paragraphBreak;
        else if (key === "backspace" || key === "delete") fn = () => erase(key === "delete",combo);
        else if (!combo && !event.shiftKey && key.startsWith("arrow")) {
            safe(() => { if (move(event.key)) event.preventDefault(); });
            return;
        }
        if (!fn) return;
        event.preventDefault();
        event.stopPropagation();
        safe(fn);
    });
    reader.addEventListener("beforeinput",event => {
        if (!owns(event)) return;
        if (composition && (event.isComposing || /Composition/.test(event.inputType))) return;
        event.preventDefault();
        if (!active() || composition || selecting) return;
        safe(() => {
            switch (event.inputType) {
            case "insertText": case "insertReplacementText":
                if (typeof event.data === "string") write(read(current),event.data);
                break;
            case "insertFromPaste": {
                if (event.dataTransfer) clipboard.paste(event.dataTransfer);
                else if (event.data) model.type(current,read(current),event.data,true);
                break;
            }
            case "insertParagraph": case "insertLineBreak":
                if (event.inputType==="insertParagraph") paragraphBreak();
                else model.type(current,read(current),"\n");
                break;
            case "deleteWordBackward": case "deleteWordForward": case "deleteContentForward": case "deleteContentBackward":
                erase(event.inputType.endsWith("Forward"),event.inputType.includes("Word"));
                break;
            case "historyUndo": case "historyRedo": historyStep(event.inputType === "historyUndo"); break;
            case "formatBold": style("strong"); break;
            case "formatItalic": style("em"); break;
            case "formatUnderline": style("u"); break;
            }
        });
    });
    reader.addEventListener("input",event => {
        if (!owns(event) || composition) return;
        // An uncancelable platform mutation must not introduce arbitrary DOM.
        paint(current,atoms);
        place(current,lastPoint?.offset ?? 0);
    });
    reader.addEventListener("paste",event => {
        if (!owns(event)) return;
        event.preventDefault();
        if (!composition && active()) clipboard.paste(event.clipboardData);
    });
    for (const type of ["dragover","drop"]) reader.addEventListener(type,event => {
        if (current) event.preventDefault();
    });
    tools.onmousedown = event => event.preventDefault();
    for (const button of styles) button.onclick = () => safe(() => style(button.dataset.style));
    undo.onclick = () => safe(() => historyStep(true));
    redo.onclick = () => safe(() => historyStep(false));
    $("liveDone").onclick = finish;
    $("liveReload").onclick = reload;
    $("liveRetry").onclick = finish;

    async function flush() {
        if (composition || source.composing) throw Error("请先完成输入法选字。");
        if (!model?.dirty) return;
        const {id,revision} = note();
        if (known !== revision) clearHistory();
        const {saved,point} = await model.flush(data => api("edit_live",{id,revision,...data}));
        history.push({version:revision,point});
        known = saved.revision;
        future = [];
        history = history.filter(h => known-h.version <= 30);
        $("liveFailure").hidden = true;
        buttons();
        return saved;
    }

    // Undo saved batches via native history, never restore over a title,
    // a side-panel write or another window's newer revision.
    async function restore(back,load) {
        const {id,revision} = note();
        const entry = (back ? history : future).at(-1);
        if (!entry || known !== revision) return;
        const old = [...history], next = [...future];
        (back ? old : next).pop();
        (back ? next : old).push({version:revision,point:lastPoint});
        const version = await api("restore",{id,revision,version:entry.version});
        await load(id);
        if (note()?.revision !== version || !model) return;
        known = version;
        history = old.filter(h => version-h.version <= 30);
        future = next.filter(h => version-h.version <= 30);
        const row = model.rows.find(r => String(r.path) === String(entry.point?.path)) ?? model.rows[0];
        return () => {
            if (note()?.revision === version && model?.rows.includes(row)) activate(row,entry.point?.offset,entry.point?.bias);
        };
    }
    return {bind,reset,stop,flush,restore,clearHistory,
        get dirty() { return !!model?.dirty; },
        get generation() { return generation; },
        plainText:()=>source.copy(reader),
        get composing() { return !!composition || source.composing; },
        failed(text) {
            $("liveReason").textContent = text;
            $("liveFailure").hidden = false;
        }
    };
}
