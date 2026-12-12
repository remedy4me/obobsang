import { tableGrid, cellOffset } from "./table-grid.js";

function element(type, text) {
    const el = document.createElement(type);
    if (text != null) el.textContent = text;
    return el;
}

function button(label, title, click) {
    const el = element("button", label);
    el.title = title;
    el.setAttribute("aria-label", title);
    el.onclick = click;
    return el;
}

export function tableEditor(pane, block, index, save, initialRow = 1) {
    const layout = tableGrid(block);
    if (!layout) {
        const notice = element("p", "此表格只读。需要单行表头、完整矩阵和有效合并标记，最多 256 列、5 万个单元格。");
        notice.id = "tableReadonly";
        pane.append(notice);
        return null;
    }
    const {rows, width, slots, rich} = layout;
    const header = rows[0].Children;
    const aligns = header.map((cell, i) => block.TableAligns?.[i] ?? cell.TableCellAlign ?? 0);
    const selects = [];
    const draft = new Map();
    const operation = edit => ({kind:"table", edit:{index, ...edit}});
    const root = element("div");
    root.id = "tableEdit";
    const tools = element("div");
    tools.className = "row";
    const grid = element("table");
    grid.setAttribute("aria-label", "普通表格");
    const body = grid.createTBody();
    // Bound the number of live inputs on large tables. Drafts survive paging.
    const size = Math.min(50, Math.floor(1024 / width));
    const total = rows.length - 1;
    const full = (rows.length + 1) * width > 50000;
    const group = block.Properties?.colgroup;
    const fixedColumns = group !== undefined && (typeof group !== "string" || (group !== "" && group.split("|").length !== width));
    const columnsFull = fixedColumns || width >= 256 || rows.length * (width + 1) > 50000;
    let first = 1 + Math.floor((Math.max(1, Math.min(initialRow, total)) - 1) / size) * size;
    const status = element("span");
    const prev = button("上一页", "上一页", () => display(first - size));
    const next = button("下一页", "下一页", () => display(first + size));
    const append = button("＋ 追加行", "在表格末尾追加空行并保存", () => changeRows("insert_row", rows.length));
    append.id = "tableAppendRow";
    append.disabled = full;
    const appendColumn = button("＋ 追加列", "在表格右侧追加空列并保存", () => changeColumns("insert_column", width));
    appendColumn.id = "tableAppendColumn";
    appendColumn.disabled = columnsFull;
    tools.append(status);
    if (total > size) tools.append(prev, next);
    tools.append(append, appendColumn);
    if (fixedColumns) tools.append(element("span", "列宽信息异常，已禁用增删列。"));

    function reveal(row, column) {
        // Only navigate after a successful save rerendered the table.
        if (root.isConnected) return;
        const input = pane.querySelector(`#tableEdit input[data-row="${row}"][data-column="${column}"]`);
        input?.focus({preventScroll:true});
        input?.scrollIntoView({block:"nearest", inline:"nearest"});
    }

    async function changeColumns(kind, column) {
        if (kind === "delete_column" && !confirm(`删除第 ${column + 1} 列及该列所有内容并保存当前表格？`)) return;
        await save(operation({kind, column}));
        reveal(0, kind === "insert_column" ? column : Math.min(column, width - 2));
    }

    let destination;
    async function changeRows(kind, row) {
        if (kind === "delete_row" && !confirm(`删除第 ${row} 行并保存当前表格？`)) return;
        destination = row;
        try { await save(operation({kind, row})); }
        finally { destination = undefined; }
        reveal(kind === "insert_row" ? row : Math.min(row, total - 1), 0);
    }

    function rowElement(row) {
        const tr = element("tr");
        const label = row ? `第 ${row} 行` : "表头";
        const actions = element("th", row || label);
        actions.scope = "row";
        if (row) {
            const add = button("＋", `在${label}前插入空行并保存`, () => changeRows("insert_row", row));
            add.dataset.insertRow = row;
            add.disabled = full;
            const remove = button("删", `删除${label}并保存`, () => changeRows("delete_row", row));
            remove.dataset.deleteRow = row;
            remove.disabled = total <= 1;
            actions.append(add, remove);
        }
        tr.append(actions);
        rows[row].Children.forEach((_, column) => {
            const span = slots[row * width + column];
            if (span.c !== column || span.r !== row && row !== first) return;
            const td = element(row ? "td" : "th");
            td.dataset.gridColumn = column;
            td.style.textAlign = alignment(column);
            td.colSpan = span.w;
            td.rowSpan = Math.min(span.r + span.h - row, first + size - row);
            if (span.r !== row) {
                td.append(button("续自第 " + span.r + " 行", "返回合并单元格", () => {
                    display(1 + Math.floor((span.r - 1) / size) * size);
                    choose(span);
                    selectedCell()?.scrollIntoView({block:"nearest", inline:"nearest"});
                }));
            } else {
                td.dataset.slot = row * width + column;
                td.tabIndex = 0;
                td.onclick = td.onfocusin = () => choose(span);
                fields(td, span, label);
            }
            tr.append(td);
        });
        return tr;
    }

    function columnTools() {
        const line = element("tr");
        line.append(element("th","列操作"));
        header.forEach((_, column) => {
            const td = element("th");
            const select = element("select");
            select.dataset.column = column;
            select.setAttribute("aria-label", `第 ${column + 1} 列对齐方式`);
            ["默认对齐","左对齐","居中","右对齐"].forEach((name, i) => select.add(new Option(name, String(i))));
            select.value = String(aligns[column]);
            select.onchange = () => {
                for (const el of grid.querySelectorAll(`[data-grid-column="${column}"]`)) el.style.textAlign = alignment(column);
            };
            selects.push(select);
            const controls = element("div");
            controls.className = "columnControls";
            const add = button("＋", `在第 ${column + 1} 列前插入空列并保存`, () => changeColumns("insert_column", column));
            add.dataset.insertColumn = column;
            add.disabled = columnsFull;
            const remove = button("删", `删除第 ${column + 1} 列并保存`, () => changeColumns("delete_column", column));
            remove.dataset.deleteColumn = column;
            remove.disabled = fixedColumns || width === 1;
            controls.append(select, add, remove);
            td.append(controls);
            line.append(td);
        });
        return line;
    }

    function fields(td, {cell, r:row, c:column}, label) {
        const offset = cellOffset(cell);
        const parts = (cell.Children ?? []).slice(offset);
        const source = cell.TableCellRich;
        const simple = !source && (!parts.length || parts.length === 1 && parts[0].Type === "NodeText");
        const allowed = new Set(source && Array.isArray(cell._sourceFields) ? cell._sourceFields : []);
        if (source && !allowed.size) {
            td.append(element("small","富源只读"), element("pre",source.content));
            return;
        }
        if (source) td.append(element("small","富源 · 仅替换文字"));
        (parts.length ? parts : [{Type:"NodeText",Data:""}]).forEach((part, i) => {
            const fragment = i + offset;
            if (part.Type === "NodeBr") { td.append(element("br")); return; }
            const mark = part.Type === "NodeTextMark";
            const style = mark && typeof part.TextMarkType === "string" ? part.TextMarkType : "";
            const ordinary = part.Type === "NodeText" || mark && style?.trim() &&
                style.trim().split(/\s+/).every(t => /^(text|strong|em|s|u|mark|code|sup|sub|kbd)$/.test(t));
            const original = (mark ? part.TextMarkTextContent : part.Data) ?? "";
            if (!ordinary || source && !allowed.has(fragment) || part.Children?.length ||
                typeof original !== "string" || /[\r\n\0]/.test(original)) {
                if (part.Type !== "NodeKramdownSpanIAL") td.append(element("small",
                    (mark ? part.TextMarkInlineMathContent || original : part.Type === "NodeText" && original) || "〔只读片段〕"));
                return;
            }
            const input = element("input");
            const key = [row, column, fragment].join("/");
            const edit = simple ? {kind:"cell"} : {kind:"fragment",fragment};
            input.value = draft.get(key)?.text ?? original;
            input.dataset.row = row;
            input.dataset.column = column;
            if (!simple) input.dataset.fragment = fragment;
            if (style) {
                input.dataset.style = style;
                input.title = style;
            }
            input.setAttribute("aria-label", label + "第 " + (column + 1) + " 列" +
                (simple ? "" : "第 " + (fragment + 1) + " 个片段"));
            input.oninput = () => {
                if (input.value === original) draft.delete(key);
                else draft.set(key, {...edit, row, column, text:input.value});
            };
            input.onpaste = event => {
                if (/[\r\n\0]/.test(event.clipboardData?.getData("text/plain"))) {
                    event.preventDefault();
                    document.getElementById("blockError").textContent = "单元格只支持单行文本，未粘贴多行内容。";
                }
            };
            td.append(input);
        });
    }

    let active;
    const area = element("div");
    area.className = "row spanControls";
    const position = element("span", "选中单元格后可向右、向下合并");
    function extent(id, label) {
        const el = element("input");
        el.id = id;
        el.type = "number";
        el.min = el.value = "1";
        el.disabled = true;
        el.setAttribute("aria-label", label);
        el.oninput = updateArea;
        return el;
    }
    const height = extent("tableMergeRows","合并行数");
    const length = extent("tableMergeColumns","合并列数");
    const merge = button("合并并保存","按行合并内容，以换行分隔", () => reshape("merge"));
    const split = button("拆分并保存","拆分后内容保留在左上角", () => reshape("split"));
    merge.id = "tableMerge";
    split.id = "tableSplit";
    merge.disabled = split.disabled = true;
    const hint = element("small");
    area.append(position, height, "行 ×", length, "列", merge, split, hint);
    const selectedCell = () => active && grid.querySelector('[data-slot="' + (active.r * width + active.c) + '"]');
    function choose(span) {
        if (span === active) return;
        active = span;
        position.textContent = (span.r ? "第 " + span.r + " 行" : "表头") + " · 第 " + (span.c + 1) + " 列起";
        height.value = span.h;
        length.value = span.w;
        height.max = span.r ? rows.length - span.r : 1;
        length.max = width - span.c;
        height.disabled = !span.r;
        length.disabled = false;
        split.disabled = span.h * span.w === 1;
        updateArea();
    }
    function updateArea() {
        const h = height.valueAsNumber, w = length.valueAsNumber;
        let reason = "";
        const {r, c} = active;
        if (!height.checkValidity() || !length.checkValidity() || !h || !w) reason = "请填写范围内的整数";
        else if (h === active.h && w === active.w) reason = "增加行数或列数可合并";
        else {
            let sources = 0, occupied = 0;
            outer: for (let y = r; y < r + h; y++) {
                for (let x = c; x < c + w; x++) {
                    const slot = slots[y * width + x];
                    if (slot.r < r || slot.c < c || slot.r + slot.h > r + h || slot.c + slot.w > c + w)
                        reason = "请完整包含已有合并区域";
                    else if (y === slot.r && x === slot.c) {
                        if (slot.cell.TableCellRich) sources++;
                        else if (slot.cell.Children?.length > cellOffset(slot.cell)) occupied++;
                        if (sources > 1 || sources && occupied) reason = "富源单元格只能与空白格合并";
                    }
                    if (reason) break outer;
                }
            }
        }
        for (const td of grid.querySelectorAll("[data-slot]")) {
            const s = slots[Number(td.dataset.slot)];
            td.classList.toggle("selectedSlot", s === active);
            td.classList.toggle("mergeSlot", !reason && s.r >= r && s.r < r+h && s.c >= c && s.c < c+w);
        }
        merge.disabled = !!reason;
        hint.textContent = reason || (r && r + h > first + size ? "包含后续页面，" : "") + "按行合并，拆分时内容留在左上角";
    }
    async function reshape(kind) {
        const {r:row,c:column} = active;
        const edit = {kind,row,column};
        if (kind === "merge") {
            edit.rows = height.valueAsNumber;
            edit.columns = length.valueAsNumber;
        }
        await save(operation(edit));
        reveal(row,column);
    }

    function alignment(column) {
        return ["start", "left", "center", "right"][selects[column].value];
    }

    function display(start) {
        first = start;
        active = null;
        height.disabled = length.disabled = merge.disabled = split.disabled = true;
        position.textContent = "选中单元格后可向右、向下合并";
        hint.textContent = "";
        grid.querySelectorAll(".selectedSlot,.mergeSlot").forEach(td => td.classList.remove("selectedSlot","mergeSlot"));
        const last = Math.min(total, first + size - 1);
        status.textContent = total > size ? `${first}–${last} / ${total} 行` : `${total} 行 · ${width} 列`;
        prev.disabled = first === 1;
        next.disabled = last === total;
        body.replaceChildren();
        for (let row = first; row <= last; row++) body.append(rowElement(row));
    }

    grid.createTHead().append(columnTools(), rowElement(0));
    display(first);
    if (rich) tools.append(element("small","富源只支持修改可核对的文字，请保留首尾空格，不要添加 Markdown 标记。"));
    root.append(tools, area, grid);
    pane.append(root);
    return {
        rich,
        get row() { return destination ?? first; },
        changes() {
            const edits = Array.from(draft.values(), operation);
            selects.forEach((select, column) => {
                const align = Number(select.value);
                if (align !== aligns[column]) edits.push(operation({kind:"align", column, align}));
            });
            return edits;
        },
    };
}
