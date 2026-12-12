// Validate once per shared column. Rows only need one button each; the active
// editor mounts a single page of choices, even in a large attribute view.
const catalogs = new WeakMap();
const pageSize = 48;

function catalog(options) {
    if (!Array.isArray(options) || !options.length) return null;
    if (catalogs.has(options)) return catalogs.get(options);
    const indices = new Map();
    for (const name of options) {
        if (typeof name !== "string" || !name.trim() || name.includes("\0") || indices.has(name)) {
            catalogs.set(options, null);
            return null;
        }
        indices.set(name, indices.size);
    }
    const result = {names:[...indices.keys()], indices};
    catalogs.set(options, result);
    return result;
}

function valid(selected, multi, options) {
    return options && Array.isArray(selected) && (multi || selected.length <= 1) &&
        selected.length === new Set(selected).size && selected.every(name => options.indices.has(name));
}

export function choiceEditor(column, cell, onChange) {
    const button = document.createElement("button");
    button.type = "button";
    button.className = "av-choice";
    button.dataset.kind = column.kind;
    const multi = column.kind === "mSelect";
    const options = catalog(column.options);
    if ((!multi && column.kind !== "select") || cell.editable === false || !valid(cell.selected, multi, options)) {
        button.disabled = true;
        button.textContent = cell.text || "—";
        button.title = "当前选项不可编辑，已保留原值。";
        return button;
    }

    const label = column.name || (multi ? "多选" : "单选");
    let selected = [...cell.selected];
    function update() {
        button.textContent = selected.join("、") || "请选择";
        button.classList.toggle("empty", !selected.length);
        button.title = label + " · " + button.textContent;
        button.setAttribute("aria-label", button.title);
    }
    update();
    button.setAttribute("aria-haspopup", "dialog");
    button.onclick = () => {
        if (document.getElementById("avChoiceDialog")) return;
        pick(label, multi, options, selected, names => {
            if (!valid(names, multi, options)) return;
            if (selected.length === names.length && selected.every((name, i) => names[i] === name)) return;
            selected = names;
            update();
            onChange([...selected]);
        });
    };
    return button;
}

function pick(label, multi, options, selected, apply) {
    const dialog = document.createElement("dialog");
    dialog.id = "avChoiceDialog";
    dialog.setAttribute("aria-labelledby", "avChoiceHeading");
    dialog.innerHTML = `
        <div class="row"><h3 id="avChoiceHeading"></h3><button id="avChoiceClear">清空</button></div>
        <input id="avChoiceFilter" type="search" aria-label="搜索选项" placeholder="搜索选项">
        <div id="avChoiceOptions" role="group" aria-labelledby="avChoiceHeading"></div>
        <div class="row">
            <span id="avChoiceCount" role="status"></span>
            <button id="avChoicePrev">上一页</button><button id="avChoiceNext">下一页</button>
        </div>
        <div class="row"><button id="avChoiceCancel">取消</button><button id="avChoiceApply">应用</button></div>`;
    const $ = id => dialog.querySelector("#avChoice" + id);
    const list = $("Options");
    const filter = $("Filter");
    const draft = new Set(selected);
    let matches = options.names;
    let start = Math.floor((options.indices.get(selected[0]) ?? 0) / pageSize) * pageSize;
    $("Heading").textContent = label + (multi ? " · 多选" : " · 单选");

    function status() {
        const last = Math.min(start + pageSize, matches.length);
        const range = matches.length > pageSize ? (start + 1) + "–" + last + " / " : "";
        $("Count").textContent = range + matches.length + " 项 · 已选 " + draft.size;
        $("Clear").disabled = !draft.size;
        $("Prev").hidden = $("Next").hidden = matches.length <= pageSize;
        $("Prev").disabled = !start;
        $("Next").disabled = last === matches.length;
    }
    function render() {
        list.replaceChildren();
        for (const name of matches.slice(start, start + pageSize)) {
            const item = document.createElement("label");
            const input = document.createElement("input");
            input.type = multi ? "checkbox" : "radio";
            input.name = "avChoice";
            input.value = name;
            input.dataset.index = options.indices.get(name);
            input.checked = draft.has(name);
            input.onchange = () => {
                if (!multi) draft.clear();
                if (input.checked) draft.add(name);
                else draft.delete(name);
                status();
            };
            item.append(input, name);
            list.append(item);
        }
        if (!matches.length) list.textContent = "没有匹配的选项";
        list.scrollTop = 0;
        status();
    }
    function close() {
        dialog.close();
        dialog.remove();
    }

    filter.oninput = () => {
        const term = filter.value.toLocaleLowerCase();
        matches = term ? options.names.filter(name => name.toLocaleLowerCase().includes(term)) : options.names;
        start = 0;
        render();
    };
    $("Prev").onclick = () => { start -= pageSize; render(); };
    $("Next").onclick = () => { start += pageSize; render(); };
    $("Clear").onclick = () => {
        draft.clear();
        render();
        filter.focus();
    };
    $("Cancel").onclick = close;
    dialog.oncancel = event => { event.preventDefault(); close(); };
    $("Apply").onclick = () => {
        close();
        apply([...draft]);
    };
    dialog.onkeydown = event => {
        if (event.isComposing) return;
        const target = event.target;
        if (event.key === "Escape") {
            event.preventDefault();
            close();
        } else if ((event.ctrlKey || event.metaKey) && event.key === "Enter") {
            event.preventDefault();
            $("Apply").click();
        } else if (target === filter && event.key === "ArrowDown") {
            event.preventDefault();
            list.querySelector("input")?.focus();
        } else if (list.contains(target) && event.key === "Enter") {
            event.preventDefault();
            target.click();
        } else if (multi && list.contains(target) && ["ArrowUp","ArrowDown"].includes(event.key)) {
            event.preventDefault();
            const item = target.parentElement;
            const next = event.key === "ArrowDown" ? item.nextElementSibling : item.previousElementSibling;
            next?.querySelector("input").focus();
        }
    };
    render();
    document.body.append(dialog);
    dialog.showModal();
    filter.focus();
}
