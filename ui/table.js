import {choiceEditor} from "./av-choices.js";
import {galleryCover} from "./av-cover.js";
const $ = id => document.getElementById(id);

// The active view belongs to this window. Reopening a database should not
// overwrite any SiYuan block's own view selection.
const selections = new Map();

export async function openTable(api, file) {
    const dialog = $("database");
    if (dialog.open) return;
    const selected = selections.get(file.id);
    let table;
    if (file.mapping) {
        const {view, gallery} = file.mapping;
        table = await api(gallery ? "gallery_view" : "table_view", {id:file.id, view});
    } else if (selected) {
        try {
            table = await api(selected.op, {id:file.id, view:selected.view});
        } catch {
            // A synchronized database may no longer contain the selected view.
            selections.delete(file.id);
        }
    }
    table ??= await api("table", {id:file.id});
    if (!table.gallery && !table.views.length && table.galleries.length) {
        table = await api("gallery_view", {id:file.id, view:table.galleries[0].id});
    }
    if (dialog.open) return;
    renderTable(api, file, table);
    dialog.showModal();
}

function galleryCard(row, columns, settings) {
    const card = document.createElement("article");
    card.className = "gallery-card";
    card.dataset.row = row.id;
    const values = row.cells.map(cell => cell.text);
    columns.forEach((column, index) => {
        const primary = column.kind === "block";
        const text = values[index];
        if (!text && !primary && !settings.show_empty) return;
        const field = document.createElement(primary ? "h4" : "div");
        const label = column.name || column.kind;
        field.setAttribute("aria-label", label);
        field.dataset.column = column.id;
        if (settings.full_rows.includes(column.id)) field.className = "gallery-full";
        if (settings.show_labels && !primary) {
            const caption = document.createElement("small");
            caption.textContent = label;
            field.append(caption);
        }
        const value = document.createElement("span");
        value.textContent = text || (primary ? "无标题" : "—");
        if (["select", "mSelect"].includes(column.kind)) value.className = "gallery-choice";
        field.append(value);
        card.append(field);
    });
    if (!card.children.length) card.textContent = "无可见字段";
    return {element:card, values};
}

function renderTable(api, file, table) {
    const dialog = $("database");
    const chooser = $("tableView");
    const name = $("tableViewName");
    const title = $("tableNewTitle");
    const error = $("tableError");
    const identity = {id:file.id, revision:table.revision};
    const active = table.view;
    const gallery = table.gallery;
    if (!file.mapping) {
        if (active) selections.set(file.id, {view:active, op:gallery ? "gallery_view" : "table_view"});
        else selections.delete(file.id);
    }
    const changes = new Map();
    let sort = -1;
    let direction = 1;
    const collator = new Intl.Collator("zh-CN", {numeric: true});
    const cards = $("galleryCards");
    const sortField = $("gallerySort");
    const directionButton = $("galleryDirection");
    cards.hidden = $("galleryNotice").hidden = $("galleryTools").hidden = !gallery;
    $("tableScroll").hidden = $("tableFooter").hidden = !!gallery;
    cards.replaceChildren();
    $("tableRows").replaceChildren();
    $("tableHeads").replaceChildren();
    sortField.onchange = directionButton.onclick = null;
    if (gallery) {
        cards.style.setProperty("--card-width", gallery.width + "px");
        cards.classList.toggle("compact", gallery.compact);
        $("galleryNotice").textContent = gallery.has_rules
            ? "画廊只读，暂未应用原视图分组和筛选规则。"
            : "画廊只读，临时排序和筛选仅在当前窗口生效。";
        sortField.replaceChildren(new Option("视图原序", "-1"), ...table.columns.map((c, index) =>
            new Option(c.name || c.kind, String(index))));
        directionButton.disabled = true;
        directionButton.textContent = "升序";
        sortField.onchange = () => {
            sort = Number(sortField.value);
            directionButton.disabled = sort < 0;
            draw();
        };
        directionButton.onclick = () => {
            direction *= -1;
            directionButton.textContent = direction === 1 ? "升序" : "降序";
            draw();
        };
    }
    const nodes = table.rows.map(row => {
        if (gallery) {
            const card = galleryCard(row, table.columns, gallery);
            const cover = galleryCover(api, file, table, row);
            if (cover) card.element.prepend(cover);
            return card;
        }
        const tr = document.createElement("tr");
        tr.dataset.row = row.id;
        const values = row.cells.map(cell => cell.text);
        row.cells.forEach((cell, index) => {
            const td = tr.insertCell();
            if (!cell.editable) {
                td.textContent = cell.text;
                return;
            }
            const column = table.columns[index];
            if (column.kind === "select" || column.kind === "mSelect") {
                const selected = cell.selected ?? [];
                const choice = choiceEditor(column, {...cell, selected}, names => {
                    const text = JSON.stringify(names);
                    if (text === JSON.stringify(selected)) changes.delete(choice);
                    else changes.set(choice, {row:row.id, column:column.id, text});
                    values[index] = names.join("、");
                    choice.classList.toggle("modified",changes.has(choice));
                    $("tableSave").disabled = !changes.size;
                });
                td.append(choice);
                return;
            }
            const input = document.createElement("input");
            input.setAttribute("aria-label", column.name);
            input.value = cell.text;
            input.oninput = () => {
                values[index] = input.value;
                if (input.value === cell.text) changes.delete(input);
                else changes.set(input, {row: row.id, column: column.id, text: input.value});
                input.classList.toggle("modified", changes.has(input));
                $("tableSave").disabled = !changes.size;
            };
            td.append(input);
        });
        return {element:tr, values};
    });
    function draw() {
        const term = $("tableFilter").value.toLocaleLowerCase();
        const visible = nodes.filter(row => !term || row.values.some(v => v.toLocaleLowerCase().includes(term)));
        if (sort !== -1) {
            const numeric = ["number", "rollup"].includes(table.columns[sort].kind);
            visible.sort((a,b) => {
                const left = a.values[sort], right = b.values[sort];
                if (!left || !right) return Number(!left) - Number(!right);
                if (numeric && Number.isFinite(+left) && Number.isFinite(+right)) return direction * (+left - +right);
                return direction * collator.compare(left, right);
            });
        }
        (gallery ? cards : $("tableRows")).replaceChildren(...visible.map(row => row.element));
        $("tableCount").textContent = visible.length + " / " + nodes.length + (gallery ? " 张卡片" : " 行");
    }
    if (!gallery) $("tableHeads").replaceChildren(...table.columns.map((col, index) => {
        const th = document.createElement("th");
        const button = document.createElement("button");
        button.textContent = col.name || col.kind;
        button.title = col.kind;
        button.onclick = () => {
            direction = sort === index ? -direction : 1;
            sort = index;
            for (const header of $("tableHeads").children) header.removeAttribute("aria-sort");
            th.setAttribute("aria-sort", direction > 0 ? "ascending" : "descending");
            draw();
        };
        th.append(button);
        return th;
    }));
    $("tableName").textContent = table.name || "未命名数据库";
    $("tableFilter").placeholder = gallery ? "筛选当前画廊" : "筛选当前表格";
    $("tableFilter").value = "";
    $("tableFilter").oninput = draw;
    error.textContent = "";
    name.value = title.value = "";
    $("tableAddForm").hidden = !table.can_add_row;
    $("tableViewTools").hidden = !table.views.length && !table.galleries.length && !table.can_add_view;
    name.parentElement.hidden = $("tableRenameView").hidden = $("tableAddView").hidden = !!gallery;
    $("tableRenameView").disabled = !active || !!gallery;
    $("tableAddView").disabled = !table.can_add_view || !!gallery;
    const visible = file.mapping?.visible && new Set(file.mapping.visible);
    const shown = view => !visible || visible.has(view.id) || view.id === active;
    chooser.replaceChildren(...table.views.filter(shown).map(v => new Option(v.name || "未命名视图", v.id)),
        ...table.galleries.filter(shown).map(v => new Option((v.name || "未命名") + " · 画廊", v.id)));
    const remember = $("tableRemember");
    remember.hidden = !file.remember || !active;
    remember.disabled = Boolean(file.mapping?.explicit && active === file.mapping.view);
    remember.textContent = remember.disabled ? "此块默认视图" : "设为此块默认视图";
    remember.onclick = () => {
        if (!file.remember || !active) return;
        if (hasDraft()) {
            error.textContent = "请先完成当前修改，再保存默认视图。";
            return;
        }
        run(async () => {
            await file.remember(active, table.revision);
            Object.assign(file.mapping, {view:active, gallery:Boolean(gallery), explicit:true});
            remember.textContent = "此块默认视图";
            remember.disabled = true;
        });
    };
    chooser.value = active;
    chooser.disabled = !chooser.options.length;

    async function run(operation) {
        if (dialog.inert) return;
        dialog.inert = true;
        error.textContent = "";
        try {
            await operation();
        } catch (e) {
            error.textContent = String(e);
        } finally {
            dialog.inert = false;
        }
    }
    async function reload(view) {
        const operation = table.galleries.some(v => v.id === view) ? "gallery_view" : "table_view";
        const current = view ? await api(operation, {id:file.id, view})
                             : await api("table", {id:file.id});
        renderTable(api, file, current);
    }
    function hasDraft() {
        return changes.size || name.value.trim() || title.value.trim();
    }
    chooser.onchange = () => {
        const next = chooser.value;
        // Keep the displayed selection consistent if a read fails or is blocked.
        chooser.value = active;
        if (next === active) return;
        if (hasDraft()) {
            error.textContent = "请先保存单元格修改，并完成或清空视图名称和新行标题。";
            return;
        }
        run(() => reload(next));
    };
    function writeView(create) {
        if (gallery) return;
        if (changes.size) {
            error.textContent = "请先保存单元格修改，再操作视图。";
            return;
        }
        const label = name.value.trim();
        if (!label) {
            error.textContent = "请输入视图名称。";
            name.focus();
            return;
        }
        run(async () => {
            const rowDraft = title.value;
            let view = active;
            if (create) {
                view = await api("add_table_view", {...identity, name:label});
            } else {
                await api("rename_table_view", {...identity, view, name:label});
            }
            name.value = "";
            await reload(view);
            title.value = rowDraft;
        });
    }
    $("tableAddView").onclick = () => writeView(true);
    $("tableRenameView").onclick = () => writeView(false);
    $("tableAddForm").onsubmit = event => {
        event.preventDefault();
        if (gallery) return;
        if (changes.size) {
            error.textContent = "请先保存单元格修改，再添加新行。";
            return;
        }
        run(async () => {
            const viewDraft = name.value;
            const row = await api("add_table_row", {...identity, title:title.value});
            title.value = "";
            await reload(active);
            name.value = viewDraft;
            const inserted = [...$("tableRows").rows].find(tr => tr.dataset.row === row);
            inserted?.scrollIntoView({block:"nearest"});
        });
    };
    $("tableSave").disabled = true;
    $("tableSave").onclick = () => run(async () => {
        await api("save_table", {...identity, edits:[...changes.values()]});
        changes.clear();
        $("tableSave").disabled = true;
        if (hasDraft()) {
            const rowDraft = title.value, viewDraft = name.value;
            await reload(active);
            title.value = rowDraft;
            name.value = viewDraft;
        } else {
            dialog.close();
        }
    });
    $("tableClose").onclick = () => {
        if (!dialog.inert && (!hasDraft() || confirm("放弃尚未保存的单元格、视图名称或新行标题？"))) dialog.close();
    };
    dialog.oncancel = event => {
        event.preventDefault();
        $("tableClose").click();
    };
    draw();
}
