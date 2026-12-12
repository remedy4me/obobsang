import {
    openTable, openCards, openPlugins, openRepository,
    openTagManager, openLocalSync, openNativeHistory, openReferences,
    openGraph, openSearch, assetReport, insertDatabase,
    duplicateDocument, markdownTransfer, exportDocument, openPDF, manageBooks
} from "./dialogs.js";
import {documentDock} from "./dock.js";
import {readingPosition,restartController,restoreReading} from "./reopen.js";
import {editorCommand} from "./editor-command.js";
import {space, spaceTitle, switchSpace} from "./spaces.js";
import {installCommands} from "./commands.js";
import {documentFind} from "./find.js";
import {installPreview} from "./preview.js";
import {openAppearance} from "./appearance.js";
import {openLaunchFile} from "./launch.js";
import {installLaunchQueue} from "./launch-queue.js";
import {titleEditor} from "./title-edit.js";
import {attributeEditor} from "./attributes.js";
import {ocrDialog} from "./ocr.js";
import {liveEditor} from "./live-editor.js";
import {reader} from "./reader.js";
import {mediaReader} from "./media.js";
import {blockEditor} from "./blocks.js";
import {focusSearch, installWorkspaceUi} from "./workspace-ui.js";
const $ = id => document.getElementById(id);
installWorkspaceUi();
const win = window.__TAURI__.window.getCurrentWindow();
const changes = new BroadcastChannel("obobsang-local-" + space.channel);
$("switchSpace").title = "切换工作空间 · " + space.current.name;
$("switchSpace").setAttribute("aria-label",$("switchSpace").title);
if (space.current.id !== "default") {
    $("switchSpace").firstElementChild.textContent = space.current.name;
    $("switchSpace").classList.add("namedSpace");
}
$("switchSpace").onclick = () => transition(() => switchSpace(api,notify,restart));
const bookChanges = new Set(["change_book","change_assets","apply_asset_change","workspace","import_package","add_book","add_workspace_book","rename_book"]);
const mutations = new Set([...bookChanges,"media_mark","duplicate","apply_editor_command","edit_live","prepare_card_source","ensure_notebook_document","apply_tags","undo_tags","import_launch","set_database_view","insert_database","import_text","import_md_folder","save_attributes","edit_title","pdf_save","ocr_save","daily","edit","move","restore","restore_native_history","save","trash","create","import"]);
async function api(op, args = {}) {
    // Block undo/redo and history restoration both use restore.
    const rootTitle = note?.notebook_document && args.id === note.id &&
        (op === "edit_title" || op === "restore" || (op === "save" && args.draft.title !== note.title));
    const result = await window.__TAURI__.core.invoke("dispatch", {action: {op, ...args}});
    if (op==="apply_view_change" && result.impacts.length) {
        for (const item of result.impacts) changes.postMessage({id:item.note});
        const impact=result.impacts.find(item=>item.note===note?.id);
        if (impact && note.revision===impact.revision && !dirty && !live.dirty && !live.composing) {
            queue(async ()=>{
                if (note?.id!==impact.note || note.revision!==impact.revision || dirty || live.dirty || live.composing) return;
                const top=$("reader").scrollTop;
                $("editor").inert=true;
                try {
                    await show(impact.note);
                    $("reader").scrollTop=top;
                    await refresh();
                } finally { $("editor").inert=false; }
            });
        }
    }
    if (mutations.has(op)) changes.postMessage({
        id:op === "rename_book" || op === "ensure_notebook_document" || op === "restore_native_history" ? result : args.id,
        subtree:["move","apply_tags","undo_tags"].includes(op), books:bookChanges.has(op) || !!rootTitle
    });
    if (["trash","move","apply_sync_selection","apply_tags","undo_tags"].includes(op)) await dock.reconcile();
    if (rootTitle) {
        // A failed sidebar refresh must not turn a committed write into a retry.
        try { await loadBooks(); }
        catch (error) { notify("标题已保存，笔记本列表刷新失败。" + String(error)); }
    }
    return result;
}
function updateWindowTitle() {
    win.setTitle(note ? (note.title || "无标题").slice(0,90) + " · " + spaceTitle : spaceTitle).catch(console.error);
}
const date = time => new Date(time * 1000).toLocaleString("zh-CN");
// Native controls normalize line endings, and a one-line input removes
// them altogether. Comparing their values directly to the SQLite source
// would flatten structured notes when only the title was edited.
const formValues = () => ({title:$("title").value, body:$("body").value});
let displayed = null;
function draft(values = formValues()) {
    return {
        title:values.title === displayed.title ? note.title : values.title,
        body:values.body === displayed.body ? note.body : values.body
    };
}
let note = null, books = [], trash = false, dirty = false, limit = 100;
let treeMode = false;
let timer, searchTimer, noticeTimer, resumeLaunch;
let work = Promise.resolve();
const selectedBook = () => Number($("book").value) || null;
function target() {
    if (!books.length) throw Error("请先在「管理」中打开笔记本，或新建笔记本。");
    return selectedBook() || books[0].id;
}
const scrollingArea = () => $("body").hidden ? $("reader") : $("body");
const restart = win.label==="main" ? restartController(api,()=>readingPosition({
    book:selectedBook(),tree:treeMode,note,trash,top:scrollingArea().scrollTop
}),notify) : null;
if (restart) {
    for (const area of [$("body"),$("reader")]) area.addEventListener("scroll",()=>{
        if (area===scrollingArea() && !$("editor").inert && !document.querySelector("dialog[open]")) restart.touch();
    },{passive:true});
    window.addEventListener("obobsang-space-activated",restart.activate);
    window.addEventListener("obobsang-reopen-warning",event=>notify(event.detail));
}
const inactiveNote = () => note && !books.some(b => b.id === note.book);
const identity = () => ({id: note.id, revision: note.revision});

function notify(text) {
    clearTimeout(noticeTimer);
    $("message").textContent = text;
    $("message").hidden = false;
    noticeTimer = setTimeout(() => $("message").hidden = true, 6000);
}

function queue(fn) {
    work = work.then(fn).catch(error => {
        if ($("dialog").open) {
            $("dialogError").hidden = false;
            $("dialogError").textContent = String(error);
        } else notify(String(error));
        if (live.dirty) live.failed(String(error));
        if (dirty || live.dirty) {
            $("status").textContent = "保存失败";
            $("copy").hidden = false;
        }
    });
    return work;
}

async function save(drain = true) {
    clearTimeout(timer);
    while (dirty || live.dirty) {
        if (inactiveNote()) throw Error("当前笔记本已关闭或移入回收站。草稿已保留，请在「管理」里还原并打开后保存。");
        if (live.composing) return;
        if (!dirty) {
            $("status").textContent = "保存中…";
            const saved = await live.flush();
            note.revision = saved.revision;
            note.body = saved.body;
            $("body").value = saved.body;
            displayed.body = $("body").value;
            updateCount();
            if (!dirty && !live.dirty && !live.composing) savedLocally();
            // Background saves take one immutable batch. Keystrokes received
            // during IPC have their own timer. Navigation drains everything.
            if (!drain) break;
            continue;
        }
        const values = formValues();
        const snapshot = draft(values);
        $("status").textContent = "保存中…";
        note.revision = await api("save", {...identity(), draft: snapshot});
        if (note.body !== snapshot.body) note.structured = false;
        Object.assign(note, snapshot);
        updateWindowTitle();
        displayed = values;
        dirty = displayed.title !== $("title").value || displayed.body !== $("body").value;
        live.clearHistory();
        if (!dirty && !live.dirty && !live.composing) savedLocally();
    }
}

function savedLocally() {
    dock.saved();
    restart?.touch();
    $("status").textContent = "已保存到本机";
    $("copy").hidden = true;
    $("liveFailure").hidden = true;
    resumeLaunch?.();
}

// 切换笔记时暂停输入，确保异步读取不会覆盖刚输入的内容。
function transition(fn) {
    return queue(async () => {
        if (live.composing) return notify("请先完成输入法选字。");
        $("editor").inert = true;
        try {
            await save();
            live.stop();
            await fn();
        } finally {
            $("editor").inert = false;
        }
    });
}

function updateCount() {
    $("count").textContent = $("body").value.length + " 字符";
}

function item(title, detail, action) {
    const button = document.createElement("button");
    button.type = "button";
    const label = document.createElement("b");
    const sub = document.createElement("small");
    label.textContent = title || "无标题";
    sub.textContent = detail;
    button.append(label, sub);
    button.onclick = action;
    return button;
}

async function loadBooks(selected) {
    books = await api("books");
    // A broadcast may finish after the user has picked a different book.
    if (selected === undefined) selected = selectedBook();
    $("book").replaceChildren(new Option("全部笔记", ""), ...books.map(b => new Option(b.name, b.id)));
    $("book").value = books.some(b => b.id === selected) ? selected : "";
    for (const id of ["new","begin","daily","import"]) $(id).disabled = !books.length;
    $("book").options[0].textContent = books.length ? "全部笔记" : "无打开的笔记本";
    if (note) updateMeta();
    await dock.reconcile();
    $("renameBook").hidden = !selectedBook();
}

const preview = installPreview(api);
const finder = documentFind();
const live = liveEditor({
    api,note:() => note,notify,
    changed:() => {
        finder.reset();
        if (!dirty && !live.dirty) savedLocally();
        else scheduleSave();
    },
    finish:() => transition(() => refresh()),
    replay:back => {
        let resume;
        transition(async () => {
            const top = $("reader").scrollTop;
            resume = await live.restore(back,async id => {
                await show(id);
                $("reader").scrollTop = top;
            });
            await refresh();
        }).then(() => resume?.());
    },
    reload:() => {
        const id = note?.id;
        if (!id || live.composing || !confirm("放弃此笔记的未保存正文和标题，重新加载磁盘中的版本？")) return;
        const generation = live.generation, title = $("title").value;
        queue(async () => {
            if (note?.id !== id || live.composing || live.generation !== generation || $("title").value !== title) return;
            $("editor").inert = true;
            try {
                const current = await api("get",{id});
                dirty = false;
                clearTimeout(timer);
                await show(id,current);
                await refresh();
            } finally { $("editor").inert = false; }
        });
    }
});
const dock = documentDock({
    api, notify, transition, books:()=>books, current:()=>note, area:scrollingArea,
    changed:()=>dirty || live.dirty, composing:()=>live.composing,
    cancelSearch:()=>clearTimeout(searchTimer),
    async open(next,route,scope) {
        resetView();
        if (next) {
            $("book").value = scope?.book && books.some(b=>b.id===next.book) ? next.book : "";
            treeMode = !!scope?.tree;
        }
        await show(next?.id,next,route);
        if (!next && books.length) $("empty").querySelector("h1").textContent="请选择一篇笔记";
        await refresh();
    }
});
const openOCR = ocrDialog(api, () => refresh());
async function openDatabaseBlock(block) {
    const key = {...identity(), block};
    const mapping = await api("database_view", key);
    const remember = note.trash ? null : async (view, version) => {
        if (note?.id !== key.id || dirty || live.dirty || note.revision !== key.revision) {
            throw new Error("文档已变化，请重新打开数据库块。");
        }
        const revision = await api("set_database_view", {...key, file:mapping.file, file_revision:version, view});
        note.revision = key.revision = revision;
        $("status").textContent = "已保存此块的默认视图";
        queue(() => refresh());
    };
    return openTable(api, {id:mapping.file, mapping, remember, context:key});
}

const playback = mediaReader({
    api, identity:()=>note && !note.trash && !inactiveNote() ? identity() : null,
    bytes:args=>window.__TAURI__.core.invoke("media_bytes",args),
    download:id=>queue(async()=>notify("已保存到 "+await api("download",{id}))),
    save:args=>transition(async()=>{
        if (!note || note.id!==args.id || note.revision!==args.revision || note.trash || inactiveNote())
            throw Error("文档已更新，请重新打开后记录。");
        await api("media_mark",args);
        await show(args.id);
        await refresh();
        $("reader").scrollTop = $("reader").scrollHeight;
        notify("已在文末添加时间标记");
    })
});
const pages = reader($("reader"), $("headings"), targetId => transition(async () => {
    const from = dock.capture();
    const id = await api("resolve", {id:note.id, target:targetId});
    if (!id) return notify("目标块尚未导入或已在回收站");
    if (id !== note.id) {
        resetView();
        $("book").value = "";
        await show(id);
        await refresh();
    }
    focusBlock(targetId,from);
}), (avId,block) => transition(async () => {
    if (block) return openDatabaseBlock(block);
    const resources = await api("resources", {book:note.book});
    const file = resources.find(r => ("/" + r.path).endsWith("/storage/av/" + avId + ".json"));
    if (file) await openTable(api,file);
    else notify("此工作空间中缺少对应数据库文件");
}), id => queue(async () => notify("已保存到 " + await api("download", {id}))), asset => {
    const id = note.id;
    return transition(() => note?.id === id && !note.trash && openOCR(id, asset));
}, (file, target) => {
    const id = note.id;
    return transition(() => {
        if (note?.id !== id || note.trash) return;
        return openPDF(api, identity(), file, target, () => transition(async () => {
            if (note?.id === id) await show(id);
            await refresh();
        }));
    });
}, playback);

function hasDynamicAnchor(node) {
    return node.TextMarkBlockRefSubtype === "d" || !!node.Children?.some(hasDynamicAnchor);
}

function hasRichTable(node) {
    return !!node.TableCellRich || node.Properties?.["custom-sy-table-rich"] === "1" || !!node.Children?.some(hasRichTable);
}

async function resolveAnchors(doc, titleNodes) {
    const heading = {Children:titleNodes};
    if (!hasDynamicAnchor(doc) && !hasDynamicAnchor(heading)) return;
    try {
        const result = await api("dynamic_anchors",identity());
        for (const entry of result.items) {
            const mark = entry.path.reduce((node,index) => node?.Children?.[index], entry.title ? heading : doc);
            if (mark?.TextMarkBlockRefSubtype === "d" && mark.TextMarkBlockRefID === entry.target) {
                mark.TextMarkTextContent = entry.title ? entry.text.replaceAll("&","&amp;") : entry.text;
            }
        }
        if (result.truncated) notify("动态引用过多，部分仍显示保存时的文字");
    } catch {
        notify("动态引用更新失败，已保留原文");
    }
}

function toggleTask(block, checked) {
    const id = note.id;
    const position = $("reader").scrollTop;
    return transition(async () => {
        if (note?.id !== id || !note.structured || note.trash) return;
        await api("edit", {...identity(), edits:[{kind:"toggle_task",block,checked}]});
        await show(id);
        $("reader").scrollTop = position;
        await refresh();
    });
}

async function show(id, snapshot, route) {
    const from = dock.capture();
    finder.reset();
    note = id ? snapshot ?? await api("get", {id}) : null;
    restart?.touch();
    live.reset();
    const restore = dock.arrive(note,from,route);
    $("copy").hidden = true;
    updateWindowTitle();
    pages.reset();
    $("body").hidden = false;
    $("empty").hidden = !!note;
    $("actions").hidden = $("editor").hidden = !note;
    $("status").textContent = note ? "已保存到本机" : "本地工作区";
    if (!note) {
        displayed = null;
        $("body").value = $("title").value = $("meta").textContent = "";
        $("empty").querySelector("h1").textContent = !books.length ? "暂无打开的笔记本" :
            trash ? "回收站为空" : $("search").value ? "没有找到笔记" : "从一条笔记开始";
        const hint = $("empty").querySelector("p");
        hint.textContent = books.length ? "新建笔记，或导入 .sy、Markdown 或文本文件。" : "可在左侧「管理」中打开或还原笔记本，也可以点击 ＋ 新建。";
        hint.hidden = !!books.length && (trash || !!$("search").value);
        $("begin").hidden = trash || !books.length;
        preview.sync();
        return;
    }
    $("title").value = note.title;
    $("body").value = note.body;
    displayed = formValues();
    $("body").scrollTop = 0;
    let richTitle = false, richTable = false, failed = false;
    $("richTitle").hidden = true;
    $("title").hidden = false;
    if (note.structured) {
        try {
            const [{doc, numbers, databases}, assets] = await Promise.all([api("reader_document", identity()), api("assets", {id})]);
            const titleNodes = doc.DocumentTitle ? JSON.parse(doc.DocumentTitle.content) : null;
            richTitle = Array.isArray(titleNodes);
            richTable = hasRichTable(doc);
            if (!note.trash) await resolveAnchors(doc,titleNodes);
            const view = pages.render(doc, assets, note.trash ? null : toggleTask, titleNodes, numbers, databases);
            if (!note.trash) live.bind(doc,view);
            $("richTitle").hidden = !richTitle;
            $("title").hidden = richTitle;
            $("body").hidden = true;
        } catch (error) {
            failed = true;
            pages.reset();
            notify("无法显示块结构，已显示纯文本 · " + String(error));
        }
    }
    $("title").readOnly = note.trash || richTitle || failed;
    $("body").readOnly = note.trash || note.structured;
    $("editorCommand").hidden = note.trash || note.structured;
    $("editTitle").hidden = note.trash || !note.structured || failed;
    $("flatten").hidden = note.trash || !note.structured || failed || richTable || richTitle;
    $("original").hidden = !note.imported;
    $("insertDatabase").hidden = note.trash || failed || books.find(b=>b.id===note.book)?.workspace==null;
    $("attributes").hidden = $("blocks").hidden = $("attach").hidden = note.trash;
    $("graph").hidden = $("history").hidden = note.trash;
    $("duplicate").hidden = note.trash;
    $("remove").textContent = note.trash ? "恢复笔记" : "移到回收站";
    $("remove").disabled = !!note.notebook_document && !note.trash;
    $("remove").title = $("remove").disabled ? "笔记本文档不能移到回收站" : "";
    updateMeta();
    updateCount();
    preview.sync();
    dock.restore(restore);
}

function updateMeta() {
    $("meta").textContent = (books.find(b => b.id === note.book)?.name ?? "笔记本已关闭或移入回收站") +
        (note.structured ? "　/　块文档" : "　/　Markdown") +
        (note.notebook_document ? "　/　笔记本文档 · 修改标题会同步更改笔记本名称" : "");
}

async function showRenamedRoot(current) {
    if (current.revision === note.revision) return;
    if (dirty || live.dirty || live.composing) return notify("笔记本的根文档已更新。未保存的编辑已保留。");
    const readerTop = $("reader").scrollTop, bodyTop = $("body").scrollTop;
    const {selectionStart,selectionEnd,selectionDirection} = $("body");
    await show(current.id,current);
    $("body").setSelectionRange(selectionStart,selectionEnd,selectionDirection);
    $("body").scrollTop = bodyTop;
    $("reader").scrollTop = readerTop;
}

function updateMove(book) {
    $("move").disabled = !note || note.book !== book || !!note.notebook_document;
    $("move").title = note?.notebook_document ? "笔记本文档不能移动" : "";
}

async function refresh(reset = false) {
    const params = {book: selectedBook(), trash, query: $("search").value};
    if (!reset) dock.scope(params.book,treeMode);
    const selected = books.find(book => book.id === params.book);
    $("localSync").hidden = $("cards").hidden = $("templates").hidden = !selected?.workspace || trash;
    $("tools").hidden = !selected || trash;
    $("renameBook").hidden = !selected;
    updateMove(params.book);
    $("outline").textContent = treeMode ? "最近编辑" : "目录";
    if (treeMode && selected && !trash && !params.query) {
        const rows = await api("tree", {book: params.book});
        if (reset) { await show(rows.find(row => !row.parent)?.id); dock.scope(params.book,treeMode); }
        updateMove(params.book);
        $("items").replaceChildren(tree(rows, row => transition(async () => {
            await show(row.id);
            await refresh();
        })));
        $("trash").setAttribute("aria-current", "false");
        return;
    }
    const rows = [];
    for (let offset = 0; offset < limit; offset += 100) {
        const batch = await api("list", {...params, offset});
        rows.push(...batch);
        if (batch.length < 100) break;
    }
    if (reset) { await show(rows[0]?.id); dock.scope(params.book,treeMode); }
    updateMove(params.book);
    const nodes = rows.map(row => {
        const button = item(row.title, row.preview.trim() || date(row.updated), () =>
            transition(async () => { await show(row.id); await refresh(); }));
        button.setAttribute("aria-current", String(row.id === note?.id));
        return button;
    });
    if (rows.length === limit) nodes.push(item("加载更多", "", () => queue(() => {
        limit += 100;
        return refresh();
    })));
    $("items").replaceChildren(...nodes);
    $("trash").setAttribute("aria-current", String(trash));
}

function resetView() {
    trash = false;
    limit = 100;
    $("search").value = "";
}

function create() {
    transition(async () => {
        resetView();
        await show(await api("create", {book: target(), draft: {title: "", body: ""}}));
        await refresh();
    }).then(() => $("title").focus());
}

function changed() {
    dirty = true;
    scheduleSave();
}
function scheduleSave() {
    dock.mark();
    $("status").textContent = "尚未保存";
    updateCount();
    clearTimeout(timer);
    timer = setTimeout(() => queue(async () => {await save(false); await refresh();}), 650);
}

$("copy").onclick = () => queue(async () => {
    if ((!dirty && !live.dirty) || live.composing) return;
    if (live.dirty && !confirm("将当前可见正文另存为纯文本副本？副本不含块格式、引用关系和附件。原笔记保持不变。")) return;
    clearTimeout(timer);
    $("editor").inert = true;
    try {
        const data = draft();
        if (live.dirty) data.body = live.plainText();
        data.title = (data.title || "无标题") + "（副本）";
        const id = await api("create", {book: note.book, draft: data});
        await show(id);
        dirty = false;
        dock.mark();
        resumeLaunch?.();
        $("copy").hidden = true;
        $("message").hidden = true;
        resetView();
        $("book").value = note.book;
        await refresh();
    } finally {
        $("editor").inert = false;
    }
});
$("new").onclick = $("begin").onclick = create;
$("editorCommand").onclick = () => {
    const area = $("body");
    const id = note?.id, value = area.value;
    const start = area.selectionStart, end = area.selectionEnd;
    transition(async () => {
        if (!id || note?.id !== id || note.trash || note.structured || value !== area.value) return;
        const result = await editorCommand(api,{...identity(),path:null,start,end,text:value.slice(start,end)});
        if (result) {
            // The command already committed. Do not retry on a refresh error.
            await show(id);
            await refresh();
        }
        area.setSelectionRange(start,result?.end ?? end);
    }).then(() => { if (note?.id===id && !area.hidden) area.focus(); });
};
$("title").oninput = $("body").oninput = changed;
$("title").onkeydown = event => { if (event.key === "Enter" && !event.isComposing) { event.preventDefault(); $("body").focus(); } };
$("search").oninput = () => {
    clearTimeout(searchTimer);
    if ($("search").value.trim().startsWith("siyuan://blocks/")) return;
    searchTimer = setTimeout(() => transition(() => { limit = 100; return refresh(true); }), 250);
};
$("search").onkeydown = event => {
    const link = $("search").value.trim();
    if (event.key !== "Enter" || event.isComposing || !link.startsWith("siyuan://blocks/")) return;
    event.preventDefault();
    clearTimeout(searchTimer);
    transition(async () => {
        const target = await api("open_link", {link});
        await navigateToBlock(target.id,target.block);
    });
};
$("book").onchange = () => {
    $("renameBook").hidden = !selectedBook();
    transition(() => {limit = 100; return refresh(true);});
};
$("trash").onclick = () => transition(() => {
    trash = !trash;
    $("search").value = "";
    limit = 100;
    return refresh(true);
});
$("duplicate").onclick = () => transition(async () => {
    if (!note || note.trash) return;
    const id = await duplicateDocument(api, identity(), note.notebook_document);
    if (!id) return;
    resetView();
    await show(id);
    $("book").value = note.book;
    treeMode = true;
    await refresh();
});
$("remove").onclick = () => transition(async () => {
    if (!note) return;
    await api("trash", {...identity(), trash: !note.trash});
    await refresh(true);
});
const panel = $("dialog");
$("cancel").onclick = () => { if (!panel.inert) panel.close(); };
panel.oncancel = event => { if (panel.inert) event.preventDefault(); };
function dialog(history) {
    if (panel.open) return false;
    $("heading").textContent = history ? "选择要恢复的版本" : "新建笔记本";
    $("name").hidden = $("confirm").hidden = history;
    $("name").value = "";
    $("name").placeholder = "笔记本名称";
    $("name").setAttribute("aria-label","笔记本名称");
    $("name").removeAttribute("maxlength");
    $("confirm").textContent = "创建";
    $("versions").replaceChildren();
    $("dialogError").textContent = "";
    $("dialogError").hidden = true;
    panel.querySelector("form").onsubmit = event => event.preventDefault();
    panel.showModal();
    return true;
}

function bookDialog(mode) {
    // Keep the original id/name pair even if another window updates books.
    const selected = books.find(book => book.id === selectedBook());
    const rename = mode === "rename";
    const importing = mode === "workspace";
    if ((rename && !selected) || !dialog(false)) return;
    const input = $("name"), confirm = $("confirm");
    const help = document.createElement("p");
    help.className = "book-help";
    let scope;
    const copy = "只修改导入的工作空间副本，影响当前版本的导出。原始目录和原始文件快照保持不变。";
    if (importing) {
        $("heading").textContent = "导入思源目录或 .sy.zip 压缩包";
        help.textContent = "输入工作空间、笔记本目录或单个 .sy.zip 文件的绝对路径。压缩包会导入为独立笔记本副本，保留文档和块 ID。如 ID 重复，整批取消。";
        input.placeholder = "目录或 .sy.zip 文件的绝对路径";
        input.setAttribute("aria-label","工作空间、笔记本或 .sy.zip 路径");
        input.maxLength = 4096;
        confirm.textContent = "导入副本";
        const folder = document.createElement("button");
        folder.id="mdFolder";
        folder.type="button";
        folder.textContent="导入 Markdown 目录…";
        folder.onclick=()=>{
            const path=input.value;
            panel.close();
            transition(async()=>{
                const result=await markdownTransfer(api,{path,books,book:target(),current:note&&!note.trash?note:null});
                if(!result) return;
                try {
                    await loadBooks(result.book);
                    resetView();
                    treeMode=true;
                    await show(result.ids[0]);
                    await refresh();
                    notify("已导入 "+result.ids.length+" 篇文档，Markdown 原文保留在首版历史。");
                }catch(error){notify("已导入，刷新失败。"+String(error));}
            });
        };
        $("versions").append(folder);
    } else if (rename) {
        $("heading").textContent = "重命名笔记本";
        help.textContent = "当前笔记本「" + selected.name + "」。" + (selected.workspace ? copy : "修改本机的独立笔记本名称。") +
            "如有与笔记本 ID 相同的根文档，其普通标题也会同步更新。";
        input.value = selected.name;
        confirm.textContent = "保存名称";
    } else {
        help.textContent = "新建独立的本地笔记本。";
        if (selected?.workspace) {
            scope = document.createElement("select");
            scope.id = "bookScope";
            scope.setAttribute("aria-label","新建位置");
            scope.append(new Option("本地独立笔记本","local"),new Option("在同一工作空间副本中新建","workspace"));
            const update = () => {
                help.textContent = scope.value === "workspace" ?
                    "与「" + selected.name + "」位于同一工作空间。" + copy :
                    "独立保存在本机，不加入「" + selected.name + "」所在的工作空间副本。";
            };
            scope.onchange = update;
            update();
            $("versions").append(scope);
        }
    }
    $("versions").append(help);
    input.focus();
    if (rename) input.select();

    panel.querySelector("form").onsubmit = event => {
        event.preventDefault();
        if (!panel.open || panel.inert) return;
        const value = importing ? input.value : input.value.trim();
        const sameWorkspace = scope?.value === "workspace";
        const label = confirm.textContent;
        panel.inert = confirm.disabled = true;
        panel.setAttribute("aria-busy","true");
        confirm.textContent = importing ? "正在导入…" : "正在保存…";
        $("dialogError").hidden = true;
        transition(async () => {
            if ((rename || sameWorkspace) && selectedBook() !== selected.id)
                throw Error("所选笔记本已切换，请取消后重新打开。");
            let stats, id, rootId;
            if (importing) {
                if (!value) throw Error("请输入工作空间、笔记本或 .sy.zip 路径。");
                stats = await api(/\.sy\.zip$/i.test(value) ? "import_package" : "workspace",{path:value});
                id = stats.books[0];
            } else if (rename) {
                rootId = await api("rename_book",{book:selected.id,expected:selected.name,name:value});
            } else {
                id = sameWorkspace ? await api("add_workspace_book",{workspace:selected.workspace,name:value})
                    : await api("add_book",{name:value});
            }
            // A committed operation must not be offered for retry on refresh failure.
            try {
                if (note && note.id === rootId) await showRenamedRoot(await api("get",{id:rootId}));
                await loadBooks(id);
                if (!rename) {
                    resetView();
                    if (importing) {
                        const open = new Set(stats.books);
                        const first = books.find(book => open.has(book.id));
                        if (!selectedBook() && first) $("book").value = first.id;
                        treeMode = !!selectedBook();
                    }
                }
                await refresh(!rename);
                if (stats && !selectedBook()) notify("已导入，首个笔记本处于关闭状态，可从「管理」打开。");
                else if (stats) notify(`已导入 ${stats.books.length} 个笔记本、${stats.notes} 份文档和 ${stats.files} 个资源文件`);
            } catch (error) {
                notify("笔记本已保存，刷新失败，请重新打开窗口。" + String(error));
            }
            panel.close();
        }).finally(() => {
            panel.inert = confirm.disabled = false;
            panel.setAttribute("aria-busy","false");
            confirm.textContent = label;
        });
    };
}
async function reconcileBooks() {
    // Invalidate even a sibling notebook's cached inventory after a close.
    if ($("assetReport")?.open) {
        $("assetReport").close();
        panel.close();
    }
    await loadBooks();
    const archive=$("nativeHistoryDialog");
    if (archive?.open && !books.some(book=>String(book.id)===archive.dataset.book)) archive.close();
    if (inactiveNote()) {
        if (dirty || live.dirty || live.composing || document.querySelector('dialog[open]:not(#bookManager)')) {
            clearTimeout(timer);
            $("status").textContent = "笔记本不可用，请还原并打开";
            notify("笔记本已关闭或移入回收站。未保存的编辑已保留。");
        } else await show(null);
    } else if (!note) await show(null);
    await refresh();
}
// Keep management reachable when another window closes a book with a draft.
$("manageBooks").onclick = () => queue(async () => {
    clearTimeout(searchTimer);
    if (live.composing) return notify("请先完成输入法选字。");
    if (dirty || live.dirty) {
        await loadBooks();
        if (!inactiveNote()) await save();
    }
    live.stop();
    await manageBooks(api, reconcileBooks);
});
$("add").onclick = () => bookDialog("add");
$("renameBook").onclick = () => bookDialog("rename");
$("workspace").onclick = () => bookDialog("workspace");
$("links").onclick = () => transition(async () => {
    const result = await api("references", identity());
    return openReferences(result, jumpToBlock);
});
function historyArchive(book,id) {
    const target=books.find(b=>b.id===book);
    if (!target?.workspace) return;
    const button=item("思源文件历史",id ? "按当前文档查找，或浏览整本历史" : "只读导入原版历史，找回缺失文档",()=>{
        panel.close();
        transition(()=>{
            if (!books.some(b=>b.id===book)) throw Error("请先打开笔记本。");
            return openNativeHistory(api,target,id,()=>!dirty && !live.dirty && !live.composing,
                restored=>transition(async ()=>{
                    resetView();
                    $("book").value=book;
                    await show(restored);
                    await refresh();
                }));
        });
    });
    button.id=id?"nativeHistoryNote":"nativeHistoryBook";
    $("versions").append(button);
}
$("history").onclick = () => transition(async () => {
    const key = identity();
    const versions = await api("history", key);
    const native=note.imported && !note.notebook_document && books.find(b=>b.id===note.book)?.workspace;
    if (!versions.length && !native) return notify("还没有历史版本");
    if (!dialog(true)) return;
    for (const v of versions) {
        $("versions").append(item(v.title, date(v.updated) + " · #" + v.revision, () => {
            $("dialog").close();
            transition(async () => {
                await api("restore", {...key, version: v.revision});
                await show(key.id);
                await refresh();
            });
        }));
    }
    if (native) historyArchive(note.book,key.id);
});
$("import").onclick = () => $("files").click();
$("files").onchange = () => {
    const files = Array.from($("files").files);
    $("files").value = "";
    if (!files.length) return;
    if (files.length > 500 || files.reduce((n,f) => n + f.size, 0) > 33554432)
        return notify("每批最多 500 份文档、32 MiB");
    transition(async () => {
        const input = await Promise.all(files.map(async file =>
            new TextDecoder("utf-8", {fatal: true, ignoreBOM: true}).decode(await file.arrayBuffer())));
        const native = files.every(file => /\.sy$/i.test(file.name));
        if (!native && files.some(file => /\.sy$/i.test(file.name))) {
            return notify("请将 .sy 和 Markdown 或文本文件分批导入");
        }
        const ids = native ? await api("import", {book: target(), files: input}) :
            await api("import_text", {book:target(),files:files.map((file,i) => ({name:file.name,content:input[i]}))});
        resetView();
        await show(ids.at(-1));
        await refresh();
        notify("已导入 " + ids.length + (native ? " 份思源文档，原文可单独导出" : " 份文档，原文保留在首版历史中"));
    });
};
$("original").onclick = () => transition(async () => {
    notify("已导出至 " + await api("export", {id:note.id,original:true}));
});
$("export").onclick = () => transition(async () => {
    if (!note) return;
    const saved = await exportDocument(api, identity(), note.trash);
    if (saved) notify("已导出至 " + saved);
});
installCommands({workspace:space.current.id,notify,composing:()=>live.composing,
    context:()=>JSON.stringify([note?.id,note?.book,note?.trash,$("book").value,trash])});

document.addEventListener("keydown", event => {
    if (live.composing || event.isComposing || (!event.ctrlKey && !event.metaKey) || document.querySelector("dialog[open]")) return;
    const key = event.key.toLowerCase();
    if (key === "f" && event.shiftKey) {
        event.preventDefault();
        return $("deepSearch").click();
    }
    if (!["n","s","k"].includes(key)) return;
    event.preventDefault();
    if (key === "n" && event.shiftKey && note) $("pop").click();
    else if (key === "n") create();
    if (key === "s") queue(async () => {await save(); await refresh();});
    if (key === "k") focusSearch();
});
queue(async () => {

    await win.onCloseRequested(event => {
        event.preventDefault();
        if (document.querySelector('dialog[aria-busy="true"]')) return;
        if ($("editorCommandDialog")?.open) {
            $("editorCommandError").textContent = "请先关闭选区命令或应用预览。";
            return;
        }
        if (panel.open && !$("name").hidden) {
            $("dialogError").hidden = false;
            $("dialogError").textContent = "请先完成或取消笔记本操作。";
            return;
        }
        if ($("tagManager")?.open) {
            $("tagError").textContent = "请先关闭标签管理。";
            return;
        }
        if ($("mathDialog")?.open) {
            $("mathError").textContent = "请先插入并保存公式，或取消编辑";
            return;
        }
        if ($("pdfDialog")?.open) {
            $("pdfError").textContent = "请先保存批注或关闭 PDF 阅读器。";
            return;
        }
        if ($("ocrDialog")?.open) {
            $("ocrError").textContent = "请先保存或关闭图片文字校对";
            return;
        }
        if ($("titleEditor")?.open) {
            $("titleError").textContent = "请先保存或关闭标题编辑器";
            return;
        }
        if ($("attributeEditor")?.open) {
            $("attrError").textContent = "请先保存或关闭属性编辑器";
            return;
        }
        if ($("database").open) {
            $("tableError").textContent = "请先关闭数据库编辑器。";
            return;
        }
        if ($("liveSlashDialog")?.open) {
            $("liveSlashError").textContent = "请先完成或取消块命令。";
            return;
        }
        if ($("liveObjectDialog")?.open) {
            $("liveObjectError").textContent = "请先应用或取消行内对象编辑。";
            return;
        }
        if ($("multiBlockDialog")?.open) {
            $("multiBlockError").textContent = "请先关闭跨段格式窗口，再保存并退出块编辑。";
            return;
        }
        if ($("blockEditor").open) {
            $("blockError").textContent = "请先保存并退出块编辑。";
            return;
        }
        transition(async()=>{await restart?.flush(); await win.destroy();});
    });
    const position=await restart?.start(space.offer);
    await loadBooks(null);
    const opened = /^note-(\d+)-/.exec(win.label);
    if (opened) {
        await show(Number(opened[1]));
        trash = note.trash;
    }
    if (opened) await refresh();
    else await restoreReading(position,{
        books,show,refresh,notify,get:id=>api("get",{id}),
        select:(id,tree)=>{$("book").value=id;treeMode=tree;},
        scroll:top=>{scrollingArea().scrollTop=top;}
    });
    restart?.ready();
    updateWindowTitle();
    if (win.label === "main") {
        if (space.offer) {
            // The queue waits for this dialog to close, so a block link
            // supplied on first launch can resolve after import.
            bookDialog("workspace");
            $("name").value = space.offer;
            $("heading").textContent = "导入到「" + space.current.name + "」";
        }
        resumeLaunch = installLaunchQueue({
            api, transition, notify, review:reviewLaunchFile,
            navigate:({id,block}) => navigateToBlock(id, block)
        });
    }
});

function reviewLaunchFile(file, serial, onClose) {
    // The native import consumes the request. A subsequent navigation error
    // must never offer to re-import a document that was already committed.
    function reveal(id, book) {
        return transition(async () => {
            resetView();
            $("book").value = book || "";
            await show(id);
            await refresh();
        });
    }
    openLaunchFile({
        file, books, selected:selectedBook() || books[0]?.id, onClose,
        onImport:async book => {
            const id = await api("import_launch", {serial,book,token:file.token});
            await reveal(id, book);
        },
        onExisting:id => reveal(id, null)
    });
}

function tree(rows, select) {
    const children = new Map();
    for (const row of rows) {
        if (!children.has(row.parent)) children.set(row.parent, []);
        children.get(row.parent).push(row);
    }
    const list = document.createElement("div");
    list.className = "tree";
    function append(parent, container) {
        for (const row of children.get(parent) || []) {
            const entry = document.createElement("div");
            const label = document.createElement("button");
            label.textContent = row.title || "无标题";
            label.title = label.textContent;
            label.setAttribute("aria-current", String(note?.id === row.id));
            label.onclick = () => select(row);
            entry.append(label);
            container.append(entry);
            if (children.has(row.id)) {
                const toggle = document.createElement("button");
                toggle.type = "button";
                const branch = document.createElement("div");
                branch.className = "branch";
                const update = () => {
                    const closed = collapsed.has(row.id);
                    toggle.textContent = closed ? "▸" : "▾";
                    toggle.setAttribute("aria-expanded", String(!closed));
                    branch.hidden = closed;
                };
                toggle.setAttribute("aria-label", "折叠或展开");
                toggle.onclick = () => {
                    if (collapsed.has(row.id)) collapsed.delete(row.id);
                    else collapsed.add(row.id);
                    update();
                };
                update();
                entry.prepend(toggle);
                container.append(branch);
                append(row.id, branch);
            }
        }
    }
    append(null, list);
    return list;
}
const collapsed = new Set();
$("outline").onclick = () => transition(async () => {
    treeMode = !treeMode;
    restart?.touch();
    $("search").value = "";
    await refresh();
});
$("move").onclick = () => transition(async () => {
    if (!note || note.notebook_document) return;
    const source = books.find(b => b.id === note.book);
    const picker = document.createElement("select");
    picker.id = "moveBook";
    picker.setAttribute("aria-label","目标笔记本");
    for (const b of books.filter(b => b.workspace === source.workspace)) {
        picker.add(new Option(b.name, b.id));
    }
    picker.value = source.id;
    const targets = document.createElement("div");
    const render = async () => {
        targets.replaceChildren();
        const book = Number(picker.value);
        const rows = await api("tree", {book});
        if (book !== Number(picker.value)) return;
        const move = row => {
            $("dialog").close();
            transition(async () => {
                await api("move", {...identity(), book, parent: row?.id ?? null});
                treeMode = true;
                collapsed.clear();
                resetView();
                $("book").value = book;
                await show(note.id);
                await refresh();
            });
        };
        const root = rows.find(row => row.notebook_document);
        const destinations = root ? rows.filter(row => row !== root).map(row =>
            row.parent === root.id ? {...row,parent:null} : row) : rows;
        targets.append(item("笔记本根目录", "", () => move(null)), tree(destinations, move));
    };
    picker.onchange = () => queue(render);
    await render();
    if (!dialog(true)) return;
    $("heading").textContent = "移动文档及其子文档";
    $("versions").append(picker, targets);
});
$("graph").onclick = () => transition(() => openGraph(api, note.id, (id,block) => transition(async () => {
    if (block) return navigateToBlock(id,block);
    resetView();
    $("book").value = "";
    await show(id);
    await refresh();
}), note.book));
$("templates").onclick = () => transition(async () => {
    const book = selectedBook();
    const files = await api("templates", {book});
    if (!files.length) return notify("此工作空间未导入 Markdown 模板");
    if (!dialog(true)) return;
    $("heading").textContent = "选择模板";
    for (const file of files) {
        const entry = item(file.path.slice(10), "预览模板", () => queue(async () => {
            const body = await api("render_template", {book,resource:file.id,note:note?.book === book && !note.trash ? note.id : null});
            if (!panel.open || !entry.isConnected) return;
            const title = file.path.split("/").pop().replace(/\.md$/i,"");
            const preview = document.createElement("pre");
            preview.className = "template-preview";
            preview.textContent = body;
            $("heading").textContent = "模板预览";
            const createFromTemplate = asBlocks => {
                if (panel.inert || !panel.open) return;
                panel.inert = true;
                transition(async () => {
                    const id = asBlocks
                        ? (await api("import_text",{book,files:[{name:title + ".md",content:body}]}))[0]
                        : await api("create",{book,draft:{title,body}});
                    panel.close();
                    resetView();
                    await show(id);
                    await refresh();
                }).finally(() => {panel.inert = false;});
            };
            $("versions").replaceChildren(
                item("新建块笔记",title + " · 将 Markdown 转为可制卡的段落和标题",()=>createFromTemplate(true)),
                item("以 Markdown 源码新建",title,()=>createFromTemplate(false)),
                preview);
        }));
        $("versions").append(entry);
    }
});
$("resources").onclick = () => transition(async () => {
    const book = selectedBook();
    const files = await api("resources", {book});
    if (!dialog(true)) return;
    $("heading").textContent = "笔记本资源与导出 · " + files.length;
    const imported = books.find(b => b.id === book)?.workspace;
    $("versions").append(item("导出当前版本", imported ? "包含同批已关闭的笔记本，排除回收站" : "以思源格式导出所选笔记本", () => {
        $("dialog").close();
        queue(async () => notify("已导出至 " + await api("snapshot", {book, current: true})));
    }));
    if (imported) $("versions").append(item("导出该批次全部原始文件", "包含同批导入的其他笔记本及回收站原文", () => {
        $("dialog").close();
        queue(async () => notify("已导出至 " + await api("snapshot", {book, current: false})));
    }));
    function packageButton(id, label, detail, selection) {
        const button = item(label, detail + "。明文分享包包含引用的附件及关联数据库的完整内容，不含闪卡复习记录。", () => {
            if (!panel.open || panel.inert || !button.isConnected) return;
            panel.close();
            queue(async () => {
                if (selectedBook() !== book) throw Error("笔记本已切换，请重新选择。");
                notify("正在制作思源压缩包…");
                notify("已导出至 " + await api("export_package", {book, selection}));
            });
        });
        button.id = id;
        $("versions").append(button);
    }
    packageButton("packageBook","导出本册 .sy.zip","仅含当前笔记本，排除回收站",null);
    if (note && note.book === book && !note.trash && !note.notebook_document) {
        packageButton("packageTree","导出文档树 .sy.zip","包含「" + (note.title || "无标题") + "」及其子文档",[note.id,note.revision]);
    }
    const root = item("打开笔记本文档", imported
        ? "不存在时仅在工作空间副本中创建，保留原始目录和文件。修改标题会同步更改笔记本名称。"
        : "不存在时在本地创建。修改标题会同步更改笔记本名称。", () => {
        if (!panel.open || panel.inert || !root.isConnected) return;
        panel.inert = true;
        panel.setAttribute("aria-busy","true");
        $("dialogError").hidden = true;
        clearTimeout(searchTimer);
        transition(async () => {
            if (selectedBook() !== book) throw Error("所选笔记本已切换，请重新打开资源与导出。");
            const id = await api("ensure_notebook_document",{book});
            const current = await api("get",{id});
            resetView();
            await show(id,current);
            await refresh();
            panel.close();
        }).finally(() => {
            panel.inert = false;
            panel.setAttribute("aria-busy","false");
        });
    });
    root.id = "notebookDocument";
    $("versions").append(root);
    const inspect = item("检查附件引用", "仅分析本地副本，包含回收站和历史记录", () =>
        queue(() => assetReport(api, book, (id,block) => {
            $("dialog").close();
            transition(async () => {
                const from = dock.capture();
                resetView();
                await show(id);
                trash = note.trash;
                if (selectedBook() !== note.book) $("book").value = "";
                await refresh();
                if (block) focusBlock(block,from);
            });
        }, () => {
            panel.close();
            transition(async () => {
                if (note && !inactiveNote()) await show(note.id);
                await refresh();
            });
        })));
    inspect.id = "inspectAssets";
    $("versions").append(inspect);
    historyArchive(book,null);
    const views = files.filter(file => /(^|\/)storage\/av\/[^/]+\.json$/.test(file.path));
    for (const file of views) {
        $("versions").append(item("打开数据库 · " + file.path.split("/").at(-1), file.path, () => {
            queue(() => openTable(api, file));
        }));
    }
    for (const file of files) {
        if (views.includes(file)) continue;
        const line = document.createElement("p");
        line.textContent = file.path + " · " + file.bytes + " B";
        $("versions").append(line);
    }
});

$("flatten").onclick = () => {
    if (live.dirty || live.composing) return notify("请先完成并保存正文编辑。");
    if (!confirm("修改纯文本后，当前版本将不再保留块 ID、格式和引用。可通过历史版本恢复。继续编辑纯文本？")) return;
    finder.reset();
    live.reset();
    pages.reset();
    $("body").hidden = false;
    $("body").readOnly = false;
    $("editTitle").hidden = $("flatten").hidden = true;
    preview.sync();
    $("body").focus();
};
const openBlocks = blockEditor(api, async id => {
    await show(id);
    await refresh();
});
$("insertDatabase").onclick = () => transition(async () => {
    const key=identity();
    const result=await insertDatabase(api,key);
    if (!result) return;
    await show(key.id);
    await refresh();
    focusBlock(result.block);
    await openDatabaseBlock(result.block);
});
$("blocks").onclick = () => transition(() => openBlocks(identity()));
$("sy").onclick = () => transition(async () => notify("已导出至 " + await api("export_sy", identity())));

$("attach").onclick = () => $("attachment").click();
$("attachment").onchange = () => {
    const file = $("attachment").files[0];
    $("attachment").value = "";
    if (!file) return;
    if (!file.size || file.size > 32 * 1024 * 1024) return notify("请选择非空且不超过 32 MiB 的文件");
    const id = note.id;
    transition(async () => {
        if (note?.id !== id) throw Error("文档已切换，请重新选择附件");
        const name = JSON.stringify(file.name).replace(/[^ -~]/g, ch =>
            "\\u" + ch.charCodeAt(0).toString(16).padStart(4, "0"));
        const headers = {"x-note":String(id), "x-revision":String(note.revision), "x-name":name};
        await window.__TAURI__.core.invoke("attach", new Uint8Array(await file.arrayBuffer()), {headers});
        changes.postMessage({id});
        await show(id);
        await refresh();
        $("reader").scrollTop = $("reader").scrollHeight;
    });
};

$("pop").onclick = () => transition(() => window.__TAURI__.core.invoke("open_note", {id:note.id}));
changes.onmessage = event => queue(async () => {
    if (!event.data.books) await dock.reconcile(event.data.subtree ? null : event.data.id);
    if (event.data.books) {
        await reconcileBooks();
        if (inactiveNote() || !event.data.id) return;
    }
    if (note && (note.id === event.data.id || event.data.subtree)) {
        const current = await api("get", {id:note.id});
        if (current.revision !== note.revision) {
            if (dirty || live.dirty || live.composing || document.querySelector("dialog[open]")) {
                notify("其他窗口已更新当前笔记。未保存的编辑已保留。");
            } else {
                $("editor").inert = true;
                try {
                    if (selectedBook() && current.book !== note.book) $("book").value = current.book;
                    if (event.data.books) await showRenamedRoot(current);
                    else await show(current.id,current);
                    trash = current.trash;
                } finally {
                    $("editor").inert = false;
                }
            }
        }
    }
    await refresh();
});

function focusBlock(targetId,from) {
    const block = Array.from($("reader").querySelectorAll("[data-block]")).find(el => el.dataset.block === targetId);
    if (block?.tagName === "ARTICLE") {
        $("reader").scrollTop = 0;
    } else if (block) {
        block.scrollIntoView({block:"center"});
        block.animate([{backgroundColor:"#ed995566"}, {backgroundColor:"transparent"}], 1800);
    }
    if (block) dock.jump(from);
}

const today = new Date();
$("day").valueAsNumber = Date.UTC(today.getFullYear(), today.getMonth(), today.getDate());
$("daily").onclick = () => transition(async () => {
    const id = await api("daily", {book:target(), date:$("day").value});
    resetView();
    await show(id);
    await refresh();
});
$("manageTags").onclick = () => transition(async () => {
    const book = selectedBook();
    const scope = books.find(b => b.id === book)?.name ?? "全部笔记本";
    const rows = await api("markers", {book, tags:true});
    await openTagManager({
        api, book, scope, rows, jump:jumpToBlock,
        refresh:async () => {
            if (note && !dirty && !live.dirty && !live.composing) {
                const current = await api("get", {id:note.id});
                if (current.revision !== note.revision) await show(note.id);
            }
            await refresh();
        }
    });
});
for (const key of ["bookmarks", "tags"]) {
    $(key).onclick = () => transition(async () => {
        const rows = await api("markers", {book:selectedBook(), tags:key === "tags"});
        if (!rows.length) return notify("当前范围暂无" + $(key).textContent);
        if (!dialog(true)) return;
        $("heading").textContent = $(key).textContent;
        for (const row of rows) {
            $("versions").append(item(row.label, row.title || "无标题", () => {
                $("dialog").close();
                jumpToBlock(row.note,row.block);
            }));
        }
    });
}
$("backup").onclick = () => transition(async () => {
    const path = await api("backup");
    notify("已备份全部已保存数据（未加密）到 " + path);
});

const openTitle = titleEditor(api, async id => { await show(id); await refresh(); });
$("editTitle").onclick = () => transition(() => openTitle(identity()));
const openAttributes = attributeEditor(api, async id => { await show(id); await refresh(); });
$("attributes").onclick = () => transition(() => openAttributes(identity()));
async function navigateToBlock(id, block) {
    const from = dock.capture();
    clearTimeout(searchTimer);
    resetView();
    await show(id);
    if (selectedBook() && selectedBook() !== note.book) $("book").value = "";
    await refresh();
    if (block) focusBlock(block,from);
}
function jumpToBlock(id, block) {
    return transition(() => navigateToBlock(id, block));
}
$("deepSearch").onclick = () => transition(() =>
    openSearch(api, selectedBook(), $("search").value, jumpToBlock));
let pair = null;
$("repository").onclick = () => transition(async () => {
    if (win.label === "main" && !pair) {
        const {pairedSync} = await import("./pair-sync.js");
        pair = pairedSync(api,{
            queue, notify,
            clean:() => !dirty && !live.dirty && !live.composing && !$("editor").inert,
            async changed(ids) {
                changes.postMessage({subtree:true});
                if (note && (!ids || ids.includes(note.id)) && !dirty && !live.dirty && !live.composing) {
                    live.stop();
                    await show(note.id);
                }
                await refresh();
            }
        });
    }
    const book = books.find(b => b.id === selectedBook());
    const ready = () => !dirty && !live.dirty && !live.composing &&
        !document.querySelector("dialog[open]:not(#mergeDialog):not(#autoDialog):not(#repoDialog)");
    return openRepository(api,book?.id ?? null,book?.name,{
        ready,pair,
        changed: () => queue(async () => {
            changes.postMessage({subtree:true});
            if (note && ready()) await show(note.id);
            await refresh();
            if (!ready()) notify("已保留草稿，提交前请核对版本。");
        })
    });
});

function reopenCards(id, book) {
    return transition(async () => {
        if (note?.id !== id || selectedBook() !== book) return;
        await show(id);
        await refresh();
        if (note?.structured && !note.trash && note.book===book && !document.querySelector("dialog[open]"))
            await openCards(api,book,note,jumpToBlock,reopenCards);
    });
}
$("cards").onclick = () => transition(() => openCards(api,selectedBook(),note,jumpToBlock,reopenCards));

$("appearance").onclick = openAppearance;
$("localSync").onclick = () => transition(() => openLocalSync(api, selectedBook(), async ids => {
    changes.postMessage({subtree:true});
    if (note && ids.includes(note.id) && !dirty && !live.dirty && !live.composing) await show(note.id);
    await refresh();
}));

$("plugins").onclick = () => transition(() => openPlugins(api));
