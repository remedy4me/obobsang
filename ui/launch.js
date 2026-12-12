const types = {sy:"思源文档", markdown:"Markdown", text:"纯文本"};

function size(bytes) {
    if (bytes < 1024) return bytes + " 字节";
    if (bytes < 1024 * 1024) return (bytes / 1024).toFixed(1) + " KiB";
    return (bytes / (1024 * 1024)).toFixed(1) + " MiB";
}

function element(tag, id, text) {
    const node = document.createElement(tag);
    if (id) node.id = id;
    if (text != null) node.textContent = text;
    return node;
}

export function openLaunchFile({file, books, selected, onImport, onExisting, onClose}) {
    if (document.getElementById("launchDialog")) return;
    const {existing} = file;
    const panel = element("dialog", "launchDialog");
    panel.setAttribute("aria-labelledby", "launchHeading");
    panel.setAttribute("aria-describedby", "launchNote");
    panel.setAttribute("aria-busy", "false");

    const meta = element("div", "launchMeta");
    meta.append(element("span", null, types[file.kind]), size(file.bytes));
    const title = element("h3", "launchHeading", file.title || file.name);
    const path = element("p", "launchPath", file.path);
    const preview = element("pre", "launchPreview", file.preview || "（无正文）");
    preview.tabIndex = 0;
    preview.setAttribute("aria-label", "正文预览");
    panel.append(meta, title, path, preview);
    if (file.truncated) panel.append(element("p", "launchTruncated", "仅显示正文开头"));

    const note = element("p", "launchNote");
    const error = element("p", "launchError");
    error.setAttribute("role", "alert");
    const actions = element("div", "launchActions");
    const cancel = element("button", "launchCancel", existing?.trash ? "关闭" : "取消");
    actions.append(cancel);
    panel.append(note);
    let book, submit;
    if (existing) {
        const same = existing.same ? "内容相同" : "内容不同";
        const where = existing.trash ? "回收站中" : "本地";
        note.textContent = where + "已有同 ID 的文档「" + (existing.title || "无标题") + "」，与此文件" + same + "。";
        if (existing.trash) {
            note.append("请先在回收站中恢复该文档。");
        } else {
            note.append("打开本地文档会保留现有内容。");
            submit = element("button", "launchExisting", "打开本地文档");
        }
    } else {
        note.textContent = "将副本导入所选笔记本，原文件保持不变。";
        const label = element("label", null, "目标笔记本");
        book = element("select", "launchBook");
        for (const entry of books) {
            const option = new Option(entry.name, entry.id);
            option.selected = entry.id === Number(selected);
            book.append(option);
        }
        label.append(book);
        panel.append(label);
        submit = element("button", "launchImport", "导入副本");
        if (!books.length) {
            error.textContent = "没有可用的笔记本，请先创建笔记本。";
            book.disabled = submit.disabled = true;
        }
    }
    if (submit) actions.append(submit);
    panel.append(error, actions);

    let busy = false;
    if (submit) {
        const caption = submit.textContent;
        submit.onclick = async () => {
            if (busy || submit.disabled || !panel.open) return;
            const target = existing || books.find(entry => entry.id === Number(book.value));
            if (!target) {
                error.textContent = "请选择目标笔记本。";
                return;
            }
            busy = true;
            panel.setAttribute("aria-busy", "true");
            cancel.disabled = submit.disabled = true;
            if (book) book.disabled = true;
            submit.textContent = existing ? "正在打开…" : "正在导入…";
            error.textContent = "";
            try {
                if (existing) await onExisting(existing.id);
                else await onImport(target.id);
                panel.close();
            } catch (reason) {
                busy = false;
                panel.setAttribute("aria-busy", "false");
                cancel.disabled = submit.disabled = false;
                if (book) book.disabled = false;
                submit.textContent = caption;
                error.textContent = String(reason);
                submit.focus();
            }
        };
    }
    panel.oncancel = event => { if (busy) event.preventDefault(); };
    cancel.onclick = () => { if (!busy) panel.close(); };
    panel.onclose = () => { panel.remove(); onClose?.(); };
    document.body.append(panel);
    panel.showModal();
    (book && !book.disabled ? book : cancel).focus();
}
