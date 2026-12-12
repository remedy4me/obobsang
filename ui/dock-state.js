// Per window, never serialized. Only the current document lives in the editor.
// History entries contain a location, never a title, document body or query.
const MAX_TABS = 32;
const MAX_HISTORY = 160;
function metadata({id,book,revision,title}) {
    return {id,book,revision,title:Array.from((title || "").slice(0,240)).slice(0,120).join("")};
}

export function position(note, area) {
    if (!note || note.trash) return null;
    const pos = {id:note.id,book:note.book,revision:note.revision,
        top:Math.max(0,Math.round(area.scrollTop) || 0)};
    if (Number.isInteger(area.selectionStart)) {
        pos.start = area.selectionStart;
        pos.end = area.selectionEnd;
        pos.direction = area.selectionDirection;
    }
    return pos;
}

function same(last,pos) {
    return last && pos && last.id===pos.id && last.revision===pos.revision && last.book===pos.book &&
        last.top===pos.top && last.start===pos.start && last.end===pos.end && last.direction===pos.direction;
}

function push(stack, pos) {
    if (!pos || same(stack.at(-1),pos)) return;
    stack.push(pos);
    if (stack.length>MAX_HISTORY) stack.shift();
}

export class DockState {
    tabs = [];
    back = [];
    forward = [];
    active = null;
    serial = 0;

    find(id) { return this.tabs.find(tab=>tab.id===id); }
    snapshot() { return this.tabs.map(t=>t.id); }
    adjacent(step) {
        const i=this.tabs.findIndex(t=>t.id===this.active);
        if (i<0) return (step<0 ? this.tabs.at(-1) : this.tabs[0])?.id;
        return this.tabs[(i+step+this.tabs.length)%this.tabs.length]?.id;
    }
    neighbor(id) {
        const i=this.tabs.findIndex(t=>t.id===id);
        return i<0 ? null : (this.tabs[i+1] || this.tabs[i-1])?.id;
    }
    forget(id) {
        this.tabs=this.tabs.filter(t=>t.id!==id);
        this.back=this.back.filter(p=>p.id!==id);
        this.forward=this.forward.filter(p=>p.id!==id);
        if (this.active===id) this.active=null;
    }
    reconcile(ids, heads, hold) {
        const current=new Map(heads.map(h=>[h.id,h]));
        for (const id of ids) {
            const tab=this.find(id);
            if (!tab || (hold && this.active===id)) continue;
            const head=current.get(id);
            if (!head) this.forget(id);
            else if (head.revision>=tab.revision) Object.assign(tab,metadata(head));
        }
    }
    saved(note) {
        const tab=this.find(note?.id);
        if (!tab || note.revision<tab.revision) return false;
        const head=metadata(note);
        const renamed=head.title!==tab.title || head.book!==tab.book;
        Object.assign(tab,head);
        return renamed;
    }
    jump(from, to) {
        if (!from || !to || from.id!==to.id || from.id!==this.active || from.top===to.top) return;
        push(this.back,from);
        this.forward=[];
    }

    // Commit navigation only after the application has flushed the draft
    // and obtained the new snapshot. Reloading the same ID is not a visit.
    arrive(note, from, route={}) {
        const outgoing=this.find(from?.id);
        if (outgoing) outgoing.position=from;
        const next=note && !note.trash ? note.id : null;
        let restore=this.find(next)?.position;
        if (route.travel) {
            restore=this[route.travel].pop();
            if (outgoing) push(route.travel==="back" ? this.forward : this.back,from);
        } else if (route.close) {
            this.forget(route.close);
            for (const stack of [this.back,this.forward]) {
                while (same(stack.at(-1),restore)) stack.pop();
            }
        } else if (next!==this.active) {
            if (outgoing) push(this.back,from);
            if (next) this.forward=[];
        }
        if (note?.trash) this.forget(note.id);
        this.active=next;
        if (!next) return;
        let tab=this.find(next);
        if (!tab) {
            if (this.tabs.length===MAX_TABS) {
                this.forget(this.tabs.reduce((a,b)=>a.used<b.used ? a : b).id);
            }
            tab={};
            this.tabs.push(tab);
        }
        Object.assign(tab,metadata(note),{used:++this.serial});
        if (restore?.id===next && restore.revision===note.revision && restore.book===note.book) return restore;
    }
}

// Kept separate so shortcut policy can be exercised without a WebView.
export function shortcut(event, state) {
    const key=event.key.toLowerCase();
    const mod=event.ctrlKey || event.metaKey;
    if (event.defaultPrevented || event.isComposing || !state.tabs.length) return;
    if (event.altKey && !mod && !event.shiftKey) {
        if (key==="arrowleft") return {travel:"back"};
        if (key==="arrowright") return {travel:"forward"};
    }
    if (event.altKey || !mod) return;
    if (key==="tab") return {step:event.shiftKey ? -1 : 1};
    if (event.shiftKey) return;
    if (key==="w" && state.active) return {close:state.active};
    if (key==="pagedown") return {step:1};
    if (key==="pageup") return {step:-1};
    if (/^[1-9]$/.test(key)) {
        const id=state.tabs.at(key==="9" ? -1 : Number(key)-1)?.id;
        if (id) return {id};
    }
}
