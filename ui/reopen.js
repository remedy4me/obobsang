// Intentionally no title, body, query, file name, selection or clipboard data.
// A detached note never creates this controller.
export function readingPosition({book,tree,note,trash,top}) {
    if (trash || note?.trash) return null;
    const active=note && (!book || note.book===book) ? note : null;
    if (!book && !active) return null;
    return {
        book:book || null, tree:!!book && tree,
        note:active?.id ?? null, owner:active?.book ?? null, revision:active?.revision ?? null,
        top:active && Number.isFinite(top) ? Math.min(100000000,Math.max(0,Math.round(top))) : 0
    };
}

export function restartController(api,capture,notify,delay=360) {
    let lease,ready=false,armed=false,timer,last;
    let writing=Promise.resolve();
    const warn=error=>notify("无法保存阅读位置。"+String(error));
    function flush() {
        clearTimeout(timer);
        if (!ready || !armed || !lease) return writing;
        const position=capture(), key=JSON.stringify(position);
        if (key===last) return writing;
        const owner=lease;
        last=key;
        writing=writing.then(async()=>{
            if (owner===lease) await api("save_position",{lease:owner,position});
        }).catch(error=>{
            if (lease===owner) { lease=null; warn(error); }
        });
        return writing;
    }
    function touch() {
        if (!ready || !lease) return;
        armed=true;
        clearTimeout(timer);
        timer=setTimeout(flush,delay);
    }
    async function start(offer) {
        try {
            const {session,pending}=await api("reopen_session",{begin:true});
            lease=session.lease;
            if (session.notice) notify(session.notice);
            // In particular, cancelling a file review should not replace the
            // previous position with the incidental note under the dialog.
            armed=!pending && !offer && !session.notice;
            return pending || offer ? null : session.position;
        } catch (error) {
            notify("已跳过上次阅读位置。"+String(error));
            return null;
        }
    }
    async function configure(version,remember,enabled) {
        clearTimeout(timer);
        await writing;
        const position=enabled ? capture() : null;
        const result=await api("set_reopen",{version,remember,enabled,position});
        lease=result.lease;
        last=undefined;
        armed=enabled;
        return result;
    }
    return {start,touch,flush,configure,
        ready(){ready=true;},
        settings:async()=>(await api("reopen_session",{begin:false})).session,
        activate:()=>api("activate_space").catch(e=>notify("无法记录上次工作空间。"+String(e)))};
}

export async function restoreReading(position,{books,select,get,show,refresh,scroll,notify}) {
    if (position?.book && !books.some(b=>b.id===position.book)) position=null;
    if (position?.book) select(position.book,position.tree);
    if (position?.note) {
        let current;
        try {
            current=await get(position.note);
        } catch { /* closed, moved or removed after the native check */ }
        if (current && current.book===position.owner && !current.trash &&
            (!position.book || current.book===position.book) && books.some(b=>b.id===current.book)) {
            await show(current.id,current);
            await refresh(false);
            if (position.revision===current.revision && position.top) scroll(position.top);
            return;
        }
        notify("上次文档已变化，已跳过。");
    }
    await refresh(true);
}
