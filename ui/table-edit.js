// Keep these guards in sync with src/table_edit.rs. In particular, a rich
// cell can have a plain projected child that must never become editable.
function plain(node, type) {
    if (node?.Type !== type || Object.keys(node).some(key => /^(TableCellRich|rowspan|colspan)$/i.test(key))) return false;
    if (node.Children != null && !Array.isArray(node.Children)) return false;
    const props = node.Properties ?? {};
    return typeof props === "object" && !Array.isArray(props) && Object.entries(props).every(([key, value]) =>
        !/^(custom-sy-table-rich|rowspan|colspan|align)$/i.test(key)
        && (!/^style$/i.test(key) || (typeof value === "string" && !/text-align/i.test(value))));
}

const validAlign = value => Number.isInteger(value) && value >= 0 && value <= 3;
function validAligns(values, width) {
    return values == null || (Array.isArray(values) && values.length === width && values.every(validAlign));
}

function plainRows(block) {
    if (!plain(block, "NodeTable")) return;
    const [head, ...body] = block.Children ?? [];
    if (!plain(head, "NodeTableHead") || head.Children?.length !== 1) return;
    const rows = [head.Children[0], ...body];
    const width = rows[0]?.Children?.length;
    if (!width || width > 256 || rows.length * width > 50000 || !validAligns(block.TableAligns, width)) return;
    for (const [i, row] of rows.entries()) {
        if (!plain(row, "NodeTableRow") || row.Children?.length !== width || !validAligns(row.TableAligns, width)) return;
        for (const cell of row.Children) {
            if (!plain(cell, "NodeTableCell") || (cell.Data != null && cell.Data !== (i ? "td" : "th"))) return;
            if (cell.TableCellAlign != null && !validAlign(cell.TableCellAlign)) return;
            if (!cell.Children?.length) continue;
            const [leaf] = cell.Children;
            if (cell.Children.length !== 1 || !plain(leaf, "NodeText") || leaf.Children?.length) return;
            if (leaf.Data != null && (typeof leaf.Data !== "string" || /[\r\n\0]/.test(leaf.Data))) return;
        }
    }
    return rows;
}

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
    const rows = plainRows(block);
    if (!rows) {
        const notice = element("p", "此表格只读。仅可编辑单行表头、各行等宽的普通文本表格。富源、合并单元格、复杂内容或超出大小限制的表格会保留原样。");
        notice.id = "tableReadonly";
        pane.append(notice);
        return null;
    }
    const header = rows[0].Children;
    const width = header.length;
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
        rows[row].Children.forEach((cell, column) => {
            const td = element(row ? "td" : "th");
            if (!row) {
                const select = element("select");
                select.dataset.column = column;
                select.setAttribute("aria-label", `第 ${column + 1} 列对齐方式`);
                ["默认对齐","左对齐","居中","右对齐"].forEach((name, i) => select.add(new Option(name, String(i))));
                select.value = String(aligns[column]);
                select.onchange = () => {
                    for (const line of grid.rows) line.cells[column + 1].style.textAlign = alignment(column);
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
            }
            td.style.textAlign = alignment(column);
            const input = element("input");
            const key = row * width + column;
            const original = cell.Children?.[0]?.Data ?? "";
            input.value = draft.get(key)?.text ?? original;
            input.dataset.row = row;
            input.dataset.column = column;
            input.setAttribute("aria-label", `${label}第 ${column + 1} 列`);
            input.oninput = () => {
                if (input.value === original) draft.delete(key);
                else draft.set(key, {kind:"cell", row, column, text:input.value});
            };
            input.onpaste = event => {
                if (/[\r\n\0]/.test(event.clipboardData?.getData("text/plain"))) {
                    event.preventDefault();
                    document.getElementById("blockError").textContent = "单元格只支持单行文本，未粘贴多行内容。";
                }
            };
            td.append(input);
            tr.append(td);
        });
        return tr;
    }

    function alignment(column) {
        return ["start", "left", "center", "right"][selects[column].value];
    }

    function display(start) {
        first = start;
        const last = Math.min(total, first + size - 1);
        status.textContent = total > size ? `${first}–${last} / ${total} 行` : `${total} 行 · ${width} 列`;
        prev.disabled = first === 1;
        next.disabled = last === total;
        body.replaceChildren();
        for (let row = first; row <= last; row++) body.append(rowElement(row));
    }

    grid.createTHead().append(rowElement(0));
    display(first);
    root.append(tools, grid);
    pane.append(root);
    return {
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
