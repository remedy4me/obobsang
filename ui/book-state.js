const el = (tag, text) => {
    const node = document.createElement(tag);
    if (text != null) node.textContent = text;
    return node;
};
function button(text, action, run) {
    const node = el("button", text);
    node.type = "button";
    node.dataset.action = action;
    node.onclick = run;
    return node;
}

export async function manageBooks(api, afterChange) {
    if (document.querySelector("dialog[open]")) return;
    let catalog = await api("book_catalog"), bin = false, busy = false;
    const dialog = el("dialog");
    dialog.id = "bookManager";
    dialog.setAttribute("aria-labelledby","bookManagerTitle");
    const head = el("div"), title = el("h2","笔记本管理");
    title.id = "bookManagerTitle";
    head.className = "row";
    const cancel = button("完成","done",() => dialog.close());
    head.append(title,cancel);
    const tabs = el("div"), info = el("p"), list = el("div"), status = el("p");
    tabs.className = "row";
    list.className = "bookList";
    status.setAttribute("role","status");
    const active = button("笔记本","available",() => render(false));
    const removed = button("回收站","bin",() => render(true));
    const refresh = button("刷新","refresh",() => perform());
    tabs.append(active,removed,refresh);
    dialog.append(head,tabs,info,list,status);
    dialog.oncancel = event => {if (busy) event.preventDefault();};
    dialog.onclose = () => dialog.remove();

    async function perform(entry,change) {
        if (busy) return;
        busy = true;
        dialog.inert = true;
        dialog.setAttribute("aria-busy","true");
        status.textContent = "";
        let committed = false;
        try {
            if (entry) {
                await api("change_book", {book:entry.id,change,stamp:catalog.stamp});
                committed = true;
            }
            await afterChange();
            catalog = await api("book_catalog");
            render(bin);
            const row = list.querySelector('[data-book="'+entry?.id+'"]');
            if (row) row.scrollIntoView({block:"nearest"});
            status.textContent = change === "trash" ? "已移入笔记本回收站。" :
                change === "restore" ? "已还原，保留移入前的开关状态。" : "列表已更新。";
        } catch (error) {
            // A failed reload is not an invitation to replay a committed action.
            if (committed) list.replaceChildren();
            status.textContent = (committed ? "操作已保存，请刷新列表。" : "") + String(error);
        } finally {
            dialog.inert = false;
            dialog.setAttribute("aria-busy","false");
            busy = false;
        }
    }
    function render(trash) {
        bin = trash;
        const counts = catalog.books.reduce((n,b) => n + Number(b.trashed),0);
        active.textContent = "笔记本 · " + (catalog.books.length-counts);
        removed.textContent = "回收站 · " + counts;
        active.setAttribute("aria-pressed",String(!bin));
        removed.setAttribute("aria-pressed",String(bin));
        info.textContent = bin ? "整本还原会保留文档、历史版本和原有的文档回收站。此处不永久删除数据。" :
            "关闭后从浏览和搜索中隐藏，文件仍保留并参与当前版本导出。置顶只在本机生效。上下移动会更新同一工作空间的手动排序。";
        status.textContent = "";
        list.replaceChildren();
        const entries = catalog.books.filter(b => b.trashed === bin);
        if (!entries.length) list.append(el("p",bin ? "笔记本回收站为空。" : "暂无笔记本，可从回收站还原或新建。"));
        const groups = new Map();
        for (const entry of entries) {
            const key = entry.pinned + "/" + entry.workspace;
            if (!groups.has(key)) groups.set(key,[]);
            groups.get(key).push(entry);
        }
        for (const peers of groups.values()) peers.forEach((entry,index) => {
            const row = el("div"), meta = el("div"), name = el("b",entry.name), tools = el("div");
            name.title = entry.name;
            row.dataset.book = entry.id;
            row.className = "bookEntry";
            tools.className = "bookActions";
            const scope = entry.workspace ? "工作空间 #" + entry.workspace : "独立本";
            const badges = [entry.pinned && "置顶",entry.closed && "已关闭",scope,entry.documents+" 篇"].filter(Boolean);
            meta.append(name,el("small",badges.join(" · ")));
            row.append(meta,tools);
            const action = (text,change) => button(text,change,() => perform(entry,change));
            if (bin) tools.append(action("还原","restore"));
            else {
                const up = action("↑","up"), down = action("↓","down");
                up.disabled = !index;
                down.disabled = index === peers.length-1;
                up.setAttribute("aria-label","上移");
                down.setAttribute("aria-label","下移");
                tools.append(up,down,entry.pinned ? action("取消置顶","unpin") : action("置顶","pin"),
                    entry.closed ? action("打开","open") : action("关闭","close"),
                    button("移入回收站","ask",() => {
                        const confirm = el("div");
                        confirm.className = "bookConfirm";
                        confirm.append(el("p","将「"+entry.name+"」整本移入回收站？引用会暂时不可用。当前版本导出将排除此本，原始快照和本地备份仍包含原有数据。"),
                            button("取消","cancel",() => render(bin)),action("确认移入","trash"));
                        list.replaceChildren(confirm);
                        confirm.querySelector("button").focus();
                    }));
            }
            list.append(row);
        });
    }
    render(false);
    document.body.append(dialog);
    dialog.showModal();
}
