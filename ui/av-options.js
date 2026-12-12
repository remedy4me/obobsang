// Only these built-in swatches are painted. Legacy custom colors are opaque
// identifiers: they can be kept but must never be interpolated into styles.
export const palette = [
    "#f5d1cf","#ffe8c8","#d6eaf9","#d7eed8","#e2e3e4","#acd0fc","#fddaab",
    "#ffb0a9","#fdbfff","#b1ffff","#affad1","#fff88f","#24292e","#ffffff"
];
function swatch(node, color) {
    node.style.backgroundColor = palette.find((_,i) => String(i+1) === color) || "transparent";
}

export function optionControls(table, ready, save, review) {
    const open = document.getElementById("tableOptionsOpen");
    const fields = Array.isArray(table.option_fields) ? table.option_fields : [];
    open.hidden = !fields.length;
    open.disabled = fields.some(field => !field?.id || !Array.isArray(field.options)
        || field.options.some(option => typeof option?.name !== "string" || !option.name.trim()))
        || new Set(fields.map(field => field.id)).size !== fields.length;
    open.title = open.disabled ? "选项字段数据异常，请重新打开数据库。" : "";
    open.onclick = () => {
        if (!open.disabled && fields.length && ready() && !document.getElementById("avOptionsDialog")) edit(fields,save,review);
    };
}

function edit(fields, save, review) {
    const panel = document.createElement("dialog");
    panel.id = "avOptionsDialog";
    panel.setAttribute("aria-labelledby","avOptionsTitle");
    panel.innerHTML = `<div class="row"><h3 id="avOptionsTitle">选项管理</h3>
        <button id="avOptionsClose">关闭</button></div>
        <div id="avOptionsMain">
        <p>修改会同步到本数据库的所有视图。使用行数包含当前视图中未显示的行。</p>
        <div class="row"><select id="avOptionsField" aria-label="选项字段"></select>
        <button id="avOptionAdd">＋ 新增选项</button></div>
        <div class="av-options-body"><div>
        <input id="avOptionSearch" type="search" aria-label="查找选项" placeholder="查找选项">
        <div id="avOptionsList"></div><button id="avOptionMore">显示更多</button></div>
        <div id="avOptionEdit"><strong id="avOptionHeading"></strong>
        <div id="avOptionOrder">
        <div class="row"><span id="avOptionPosition"></span>
        <button id="avOptionUp" aria-describedby="avOptionHint">上移</button>
        <button id="avOptionDown" aria-describedby="avOptionHint">下移</button></div>
        <small id="avOptionHint"></small></div>
        <label>名称<input id="avOptionName" placeholder="输入选项名称"></label>
        <label>颜色<span class="row"><i id="avOptionSwatch" aria-hidden="true"></i>
        <select id="avOptionColor"></select></span></label>
        <label>说明<textarea id="avOptionDesc" rows="3" placeholder="选填"></textarea></label>
        <div class="row"><button id="avOptionMerge">合并到…</button><button id="avOptionDelete">删除</button>
        <button id="avOptionReset">重置</button><button id="avOptionSave">保存选项</button></div>
        </div></div></div>
        <div id="avOptionImpact" hidden><h4 id="avOptionWarning"></h4>
        <p>所有视图都会受到影响。将清除这些行中的该选项，并移除模板默认值、相关分组，以及视图、关联和汇总筛选中的该选项。清空的筛选条件也会移除。</p>
        <div class="row"><button id="avOptionBack">返回</button>
        <button id="avOptionConfirm">确认删除</button></div></div>
        <div id="avOptionError" role="alert"></div>`;
    const $ = suffix => panel.querySelector("#av" + suffix);
    const field = $("OptionsField"), search = $("OptionSearch"), list = $("OptionsList");
    const name = $("OptionName"), color = $("OptionColor"), desc = $("OptionDesc"), error = $("OptionError");
    field.replaceChildren(...fields.map(f => new Option(
        (f.name || "未命名") + (f.kind === "select" ? " · 单选" : " · 多选"), f.id)));
    let current, selected, visible, count, initialName, initialDesc, position, unique;
    function changed() {
        return name.value !== initialName || desc.value !== initialDesc ||
            color.value !== (selected?.color ?? "1");
    }
    function updateActions() {
        const dirty = changed();
        $("OptionsClose").textContent = dirty ? "放弃修改并关闭" : "关闭";
        $("OptionOrder").hidden = !selected;
        const reason = !unique ? "选项名称重复，无法调整顺序。" :
            search.value ? "请清空搜索后再调整顺序。" :
            dirty ? "请先保存或重置修改，再调整顺序。" : "";
        $("OptionUp").disabled = !!reason || position <= 0;
        $("OptionDown").disabled = !!reason || position < 0 || position >= current.options.length - 1;
        $("OptionHint").textContent = reason || "点击即保存整个字段的选项顺序并关闭。";
    }
    const paint = () => swatch($("OptionSwatch"),color.value);
    name.oninput = desc.oninput = updateActions;
    color.onchange = () => { paint(); updateActions(); };
    function select(option) {
        selected = option;
        position = current.options.indexOf(option);
        $("OptionPosition").textContent = "第 " + (position + 1) + " / " + current.options.length + " 项";
        error.textContent = "";
        $("OptionHeading").textContent = option ? "编辑选项 · 已用于 " + option.uses + " 行" : "新增选项";
        name.value = option?.name ?? "";
        desc.value = option?.desc ?? "";
        // Browsers normalize line endings in text controls.
        initialName = name.value;
        initialDesc = desc.value;
        const original = option?.color ?? "1";
        const colors = palette.map((_,i) => new Option("内置色 " + (i+1),String(i+1)));
        if (!colors.some(c => c.value === original))
            colors.unshift(new Option(original ? "保留原有自定义色" : "保留空色",original));
        color.replaceChildren(...colors);
        color.value = original;
        paint();
        updateActions();
        $("OptionMerge").hidden = !option || !review || current.options.length<2;
        $("OptionDelete").hidden = !option;
        for (const item of list.children)
            item.setAttribute("aria-pressed",String(item.dataset.name === option?.name));
    }
    function ready() {
        if (panel.inert || !$("OptionImpact").hidden) return false;
        if (changed()) {
            error.textContent = "请先保存或重置正在编辑的选项。";
            return false;
        }
        return true;
    }
    function more() {
        for (const option of visible.slice(count,count+60)) {
            const item = document.createElement("button");
            item.className = "av-option-item";
            item.dataset.name = option.name;
            item.setAttribute("aria-pressed",String(option === selected));
            const dot = document.createElement("i");
            swatch(dot,option.color);
            const label = document.createElement("span");
            label.textContent = option.name;
            const uses = document.createElement("small");
            uses.textContent = option.uses + " 行";
            item.append(dot,label,uses);
            item.title = option.desc || option.name;
            item.onclick = () => { if (ready()) select(option); };
            list.append(item);
        }
        count += 60;
        $("OptionMore").hidden = count >= visible.length;
    }
    function filter() {
        const term = search.value.trim().toLocaleLowerCase();
        visible = current.options.filter(o => o.name.toLocaleLowerCase().includes(term));
        list.replaceChildren();
        list.scrollTop = count = 0;
        if (!visible.length) list.textContent = term ? "没有匹配的选项" : "还没有选项";
        more();
    }
    search.oninput = () => { filter(); updateActions(); };
    $("OptionMore").onclick = more;
    function load() {
        current = fields.find(f => f.id === field.value);
        unique = new Set(current.options.map(o => o.name)).size === current.options.length;
        search.value = "";
        filter();
        select(current.options[0]);
    }
    field.onchange = () => {
        if (ready()) load();
        else field.value = current.id;
    };
    $("OptionAdd").onclick = () => { if (ready()) { select(); name.focus(); } };
    $("OptionReset").onclick = () => select(selected);

    function close() {
        panel.close();
        panel.remove();
    }
    $("OptionsClose").onclick = () => { if (!panel.inert) close(); };
    panel.onclose = () => panel.remove();
    function confirmDelete(show) {
        error.textContent = "";
        $("OptionsMain").hidden = show;
        $("OptionImpact").hidden = !show;
        if (show) {
            $("OptionWarning").textContent = "删除「" + selected.name + "」？已用于 " + selected.uses + " 行。";
            $("OptionBack").focus();
        } else $("OptionDelete").focus();
    }
    panel.oncancel = event => {
        event.preventDefault();
        if (panel.inert) return;
        if (!$("OptionImpact").hidden) confirmDelete(false);
        else if (ready()) close();
    };
    $("OptionBack").onclick = () => { if (!panel.inert) confirmDelete(false); };
    $("OptionMerge").onclick=()=>{if(selected&&ready()&&review)review(current,selected.name,close);};
    $("OptionDelete").onclick = () => { if (selected && ready()) confirmDelete(true); };

    async function submit(edit) {
        if (panel.inert || !panel.open) return;
        panel.inert = true;
        error.textContent = "";
        try {
            await save(current.id,edit);
            close();
        } catch (reason) {
            panel.inert = false;
            error.textContent = String(reason);
        }
    }
    function move(delta) {
        if (!selected || !unique || search.value || !ready()) return;
        const next = position + delta;
        if (current.options[position] !== selected || next < 0 || next >= current.options.length) return;
        // Use the complete field, including options beyond the loaded page.
        // Keep the original order intact until the server accepts the edit.
        const names = current.options.map(option => option.name);
        [names[position],names[next]] = [names[next],names[position]];
        return submit({action:"reorder",names});
    }
    $("OptionUp").onclick = () => move(-1);
    $("OptionDown").onclick = () => move(1);
    $("OptionConfirm").onclick = () => {
        if (!$("OptionImpact").hidden && selected) return submit({action:"remove",old:selected.name});
    };
    $("OptionSave").onclick = () => {
        if (!$("OptionImpact").hidden) return;
        const label = name.value.trim(), note = desc.value.trim();
        const bytes = new TextEncoder();
        if (!label || /[\x00-\x1f\x7f-\x9f]/.test(label) || label === "_@default@_" || bytes.encode(label).length > 4096)
            error.textContent = "请输入有效名称，不能使用保留名或控制字符，最多 4096 字节。";
        else if (current.options.some(option => option !== selected && option.name === label))
            error.textContent = "这个字段已有同名选项。";
        else if (note.includes("\0") || bytes.encode(note).length > 65536)
            error.textContent = "说明不能包含空字符，最多 64 KiB。";
        else {
            const action = selected ? {action:"update",old:selected.name} : {action:"add"};
            return submit({...action,name:label,color:color.value,desc:note});
        }
    };
    load();
    document.body.append(panel);
    panel.showModal();
}
