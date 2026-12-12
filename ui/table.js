const $ = id => document.getElementById(id);

export async function openTable(api, file) {
    const table = await api("table", {id: file.id});
    const dialog = $("database");
    const changes = new Map();
    let sort = -1;
    let direction = 1;
    const collator = new Intl.Collator("zh-CN", {numeric: true});
    const nodes = table.rows.map(row => {
        const tr = document.createElement("tr");
        const values = row.cells.map(cell => cell.text);
        row.cells.forEach((cell, index) => {
            const td = tr.insertCell();
            if (!cell.editable) {
                td.textContent = cell.text;
                return;
            }
            const input = document.createElement("input");
            const column = table.columns[index];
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
        return {tr, values};
    });
    function draw() {
        const term = $("tableFilter").value.toLocaleLowerCase();
        const visible = nodes.filter(row => row.values.some(v => v.toLocaleLowerCase().includes(term)));
        if (sort !== -1) {
            visible.sort((a,b) => direction * collator.compare(a.values[sort], b.values[sort]));
        }
        $("tableRows").replaceChildren(...visible.map(row => row.tr));
        $("tableCount").textContent = visible.length + " / " + nodes.length + " 行";
    }
    $("tableHeads").replaceChildren(...table.columns.map((col, index) => {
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
    $("tableFilter").value = "";
    $("tableFilter").oninput = draw;
    $("tableError").textContent = "";
    $("tableSave").disabled = true;
    $("tableSave").onclick = async () => {
        dialog.inert = true;
        try {
            await api("save_table", {id:file.id, revision:table.revision, edits:[...changes.values()]});
            dialog.close();
        } catch (error) {
            $("tableError").textContent = String(error);
        } finally {
            dialog.inert = false;
        }
    };
    $("tableClose").onclick = () => {
        if (!changes.size || confirm("放弃尚未保存的单元格修改？")) dialog.close();
    };
    dialog.oncancel = event => {
        event.preventDefault();
        $("tableClose").click();
    };
    draw();
    dialog.showModal();
}
