const $ = id => document.getElementById(id);
const api = (op, args = {}) => window.__TAURI__.core.invoke("dispatch", {action: {op, ...args}});
const date = time => new Date(time * 1000).toLocaleString("zh-CN");
const draft = () => ({title: $("title").value, body: $("body").value});
let note = null, books = [], trash = false, dirty = false, limit = 100;
let timer, searchTimer, noticeTimer;
let work = Promise.resolve();
const selectedBook = () => Number($("book").value) || null;
const target = () => selectedBook() || books[0].id;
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
        if (dirty) {
            $("status").textContent = "保存失败";
            $("copy").hidden = false;
        }
    });
    return work;
}

async function save() {
    clearTimeout(timer);
    while (dirty) {
        const snapshot = draft();
        $("status").textContent = "保存中…";
        note.revision = await api("save", {...identity(), draft: snapshot});
        Object.assign(note, snapshot);
        dirty = note.title !== $("title").value || note.body !== $("body").value;
        if (!dirty) {
            $("status").textContent = "已保存到本机";
            $("copy").hidden = true;
        }
    }
}

// 切换笔记时暂停输入，确保异步读取不会覆盖刚输入的内容。
function transition(fn) {
    return queue(async () => {
        $("editor").inert = true;
        try {
            await save();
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
    $("book").replaceChildren(new Option("全部笔记", ""), ...books.map(b => new Option(b.name, b.id)));
    $("book").value = selected || "";
}

async function show(id) {
    note = id ? await api("get", {id}) : null;
    $("empty").hidden = !!note;
    $("actions").hidden = $("editor").hidden = !note;
    $("status").textContent = note ? "已保存到本机" : "本地工作区";
    if (!note) {
        $("empty").querySelector("h1").textContent = trash ? "回收站为空" : $("search").value ? "没有找到笔记" : "从一条笔记开始";
        $("empty").querySelector("p").hidden = trash || !!$("search").value;
        $("begin").hidden = trash;
        return;
    }
    $("title").value = note.title;
    $("body").value = note.body;
    $("body").scrollTop = 0;
    $("title").readOnly = $("body").readOnly = note.trash;
    $("original").hidden = $("links").hidden = !note.imported;
    $("history").hidden = note.trash;
    $("remove").textContent = note.trash ? "恢复笔记" : "移到回收站";
    $("meta").textContent = books.find(b => b.id === note.book)?.name +
        (note.imported ? "　/　思源文本副本 · 原文已保留" : "　/　Markdown");
    updateCount();
}

async function refresh(reset = false) {
    const params = {book: selectedBook(), trash, query: $("search").value};
    const rows = [];
    for (let offset = 0; offset < limit; offset += 100) {
        const batch = await api("list", {...params, offset});
        rows.push(...batch);
        if (batch.length < 100) break;
    }
    if (reset) await show(rows[0]?.id);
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
    $("status").textContent = "尚未保存";
    updateCount();
    clearTimeout(timer);
    timer = setTimeout(() => queue(async () => {await save(); await refresh();}), 650);
}

$("copy").onclick = () => queue(async () => {
    if (!dirty) return;
    clearTimeout(timer);
    $("editor").inert = true;
    try {
        const data = draft();
        data.title = (data.title || "无标题") + "（副本）";
        const id = await api("create", {book: note.book, draft: data});
        await show(id);
        dirty = false;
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
$("title").oninput = $("body").oninput = changed;
$("title").onkeydown = event => { if (event.key === "Enter" && !event.isComposing) $("body").focus(); };
$("search").oninput = () => {
    clearTimeout(searchTimer);
    searchTimer = setTimeout(() => transition(() => { limit = 100; return refresh(true); }), 250);
};
$("book").onchange = () => transition(() => {limit = 100; return refresh(true);});
$("trash").onclick = () => transition(() => {
    trash = !trash;
    $("search").value = "";
    limit = 100;
    return refresh(true);
});
$("remove").onclick = () => transition(async () => {
    if (!note) return;
    await api("trash", {...identity(), trash: !note.trash});
    await refresh(true);
});
$("cancel").onclick = () => $("dialog").close();
function dialog(history) {
    $("heading").textContent = history ? "选择要恢复的版本" : "新建笔记本";
    $("name").hidden = $("confirm").hidden = history;
    $("name").value = "";
    $("versions").replaceChildren();
    $("dialogError").hidden = true;
    $("dialog").showModal();
}
$("add").onclick = () => dialog(false);
$("confirm").onclick = event => {
    event.preventDefault();
    const name = $("name").value;
    transition(async () => {
        const id = await api("add_book", {name});
        $("dialog").close();
        resetView();
        await loadBooks(id);
        await refresh(true);
    });
};
$("links").onclick = () => transition(async () => {
    const links = await api("links", {id: note.id});
    if (!links.length) return notify("没有匹配到其他已导入文档中的引用");
    dialog(true);
    $("heading").textContent = "原文中的块引用";
    for (const link of links) {
        $("versions").append(item(link.title, link.incoming ? "引用了本文" : "本文引用", () => {
            $("dialog").close();
            transition(async () => {
                resetView();
                $("book").value = "";
                await show(link.id);
                await refresh();
            });
        }));
    }
});
$("history").onclick = () => transition(async () => {
    const key = identity();
    const versions = await api("history", key);
    if (!versions.length) return notify("还没有历史版本");
    dialog(true);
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
        const ids = await api("import", {book: target(), files: input});
        resetView();
        await show(ids.at(-1));
        await refresh();
        notify("已导入 " + ids.length + " 份文本副本，原文可单独导出");
    });
};
for (const key of ["original", "export"]) {
    $(key).onclick = () => transition(async () => {
        notify("已导出至 " + await api("export", {id: note.id, original: key === "original"}));
    });
}
document.addEventListener("keydown", event => {
    if ((!event.ctrlKey && !event.metaKey) || $("dialog").open) return;
    const key = event.key.toLowerCase();
    if (!["n","s","k"].includes(key)) return;
    event.preventDefault();
    if (key === "n") create();
    if (key === "s") queue(async () => {await save(); await refresh();});
    if (key === "k") $("search").focus();
});
queue(async () => {
    const win = window.__TAURI__.window.getCurrentWindow();
    await win.onCloseRequested(event => {
        event.preventDefault();
        transition(() => win.destroy());
    });
    await loadBooks(null);
    await refresh(true);
});
