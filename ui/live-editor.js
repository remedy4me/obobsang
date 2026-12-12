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
    const active = () => current && !reader.closest("[inert]") && !document.querySelector("dialog[open]");
    function buttons() {
        undo.disabled = !model?.dirty && !history.length;
        redo.disabled = !model?.redo && (!future.length || model?.dirty);
        open.hidden = !model || !!current;
        tools.hidden = !current;
    }
    function clearHistory() {
        history = [];
        future = [];
        known = null;
        buttons();
    }
    function off() {
        armed = null;
        current?.host.removeAttribute("contenteditable");
        current?.host.removeAttribute("role");
        current?.host.removeAttribute("aria-multiline");
        current = null;
    }
    function stop() {
        off();
        buttons();
    }
    function reset() {
        generation++;
        stop();
        model = hosts = atoms = outline = lastPoint = composition = null;
        clearHistory();
        $("liveFailure").hidden = true;
    }
    function activate(row,offset=0,bias) {
        if (!row || composition) return;
        prepare(row);
        if (row !== current) {
            off();
            capture(row,atoms);
            if (!row.painted) paint(row,atoms);
            current = row;
            row.host.setAttribute("contenteditable","true");
            row.host.setAttribute("role","textbox");
            row.host.setAttribute("aria-multiline","true");
            row.host.spellcheck = false;
            buttons();
        }
        place(row,offset,bias);
        lastPoint = {path:row.path,offset,bias};
    }
    function render(from,to,point) {
        for (const {row,nodes} of from) capture(row,atoms,nodes);
        for (const {row} of from.slice(to.length)) row.host.remove();
        for (const [i,{row}] of to.entries()) {
            if (i >= from.length) to[i-1].row.host.after(row.host);
            hosts.set(row.host,row);
            row.host.dataset.liveLine = "";
            if (from[i]?.row === row) patch(row,atoms,from[i].nodes);
            else paint(row,atoms);
            if (row.type === "NodeHeading") outline(row.host);
        }
        activate(point.row,point.offset,point.bias);
    }
    function bind(doc,view) {
        reset();
        const rows = collectRows(doc,view.hosts);
        if (!rows.length) return;
        hosts = new WeakMap();
        atoms = new WeakMap();
        outline = view.updateHeading;
        for (const row of rows) {
            row.host.dataset.liveLine = "";
            hosts.set(row.host,row);
        }
        model = session(rows,{makeHost:() => document.createElement("p"),render,changed:() => {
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
        if (!model || composition || event.target.closest(interactive)) return;
        return hosts.get(event.target.closest("[data-live-line]"));
    }
    function enter(event) {
        const row = target(event);
        if (!row || row === current) return;
        const pos = clickPoint(row,event);
        event.preventDefault();
        activate(row,pos.offset,pos.bias);
    }
    reader.addEventListener("dblclick",event => { if (!current) safe(() => enter(event)); });
    reader.addEventListener("mousedown",event => {
        if (current && !event.button && !event.shiftKey) safe(() => enter(event));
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
        return current && (event.target === current.host ||
            current.host.contains(event.target) && !event.target.closest(interactive));
    }
    reader.addEventListener("compositionstart",event => {
        if (!owns(event)) return;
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
    function typingAt(sel) {
        return armed?.row === current && armed.offset === sel.start && sel.start === sel.end && armed.bias === sel.bias;
    }
    function showStyles(sel) {
        const marks = typingAt(sel) ? armed.marks : point(current.runs,sel.start,sel.bias)?.styles ?? [];
        for (const button of styles) button.setAttribute("aria-pressed",String(marks.includes(button.dataset.style)));
    }
    document.addEventListener("selectionchange",() => {
        if (!current || composition || document.activeElement !== current.host) return;
        try {
            const sel = read(current);
            if (armed && !typingAt(sel)) armed = null;
            showStyles(sel);
        } catch { /* The selection has left this block. */ }
    });
    function write(sel,value) {
        const changes = typingAt(sel) ? armed.changes : [];
        armed = null;
        if (!model.type(current,sel,value,false,changes)) place(current,sel.start+value.length,sel.bias);
    }
    function style(name) {
        if (!current || composition) return;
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
        if (!current || composition) return;
        if (model.replay(back)) return;
        if (model.busy || (back ? history.length : future.length && !model.dirty)) replay(back);
    }
    reader.addEventListener("keydown",event => {
        if (!owns(event) || !active() || composition || event.isComposing || event.keyCode === 229) return;
        const key = event.key.toLowerCase(), combo = event.ctrlKey || event.metaKey;
        if (event.altKey) return;
        let fn;
        if (combo && (key === "z" || key === "y")) fn = () => historyStep(key === "z" && !event.shiftKey);
        else if (combo && shortcuts[key]) fn = () => style(shortcuts[key]);
        else if (combo && key === "a") fn = () => {
            const range = document.createRange();
            range.selectNodeContents(current.host);
            window.getSelection().removeAllRanges();
            window.getSelection().addRange(range);
        };
        else if (key === "escape" || key === "enter" && combo) fn = finish;
        else if (key === "enter") fn = () => model.type(current,read(current),"\n",!event.shiftKey);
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
        if (!active() || composition) return;
        safe(() => {
            switch (event.inputType) {
            case "insertText": case "insertReplacementText":
                if (typeof event.data === "string") write(read(current),event.data);
                break;
            case "insertFromPaste": {
                const text = event.dataTransfer?.getData("text/plain") || event.data;
                if (text) model.type(current,read(current),text,true);
                break;
            }
            case "insertParagraph": case "insertLineBreak":
                model.type(current,read(current),"\n",event.inputType === "insertParagraph");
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
        if (composition) return;
        const text = event.clipboardData?.getData("text/plain");
        if (text) safe(() => model.type(current,read(current),text,true));
    });
    reader.addEventListener("cut",event => {
        if (!owns(event)) return;
        event.preventDefault();
        if (composition || !event.clipboardData) return;
        safe(() => {
            const selected = read(current);
            if (selected.start === selected.end) return;
            event.clipboardData.setData("text/plain",window.getSelection().toString());
            model.type(current,selected,"");
        });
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
        if (composition) throw Error("请先完成输入法选字。");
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
        get composing() { return !!composition; },
        failed(text) {
            $("liveReason").textContent = text;
            $("liveFailure").hidden = false;
        }
    };
}
