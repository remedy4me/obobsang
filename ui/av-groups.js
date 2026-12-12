const $ = id => document.getElementById(id);

export function groupControls(table, flat, update, toggleFlat) {
    const fields = table.group_fields || [];
    const grouping = table.grouping;
    const field = $("tableGroupField");
    const apply = $("tableGroupApply");
    const clear = $("tableUngroup");
    const hide = $("tableGroupHideEmpty");
    const edit = $("tableGroupFlat");
    const notice = $("tableGroupNotice");
    $("tableGroupTools").hidden = !table.view || !!table.group_error || !(fields.length || grouping);
    field.replaceChildren(...fields.map(f => new Option(f.name || "未命名字段", f.id)));
    if (grouping) field.value = grouping.field;
    field.hidden = apply.hidden = !fields.length;
    const checkField = () => {
        apply.disabled = !field.value || field.value === grouping?.field;
        field.title = field.selectedOptions[0]?.textContent || "";
    };
    field.onchange = checkField;
    checkField();
    apply.textContent = grouping ? "更换分组" : "按选项分组";
    apply.onclick = () => update(field.value, !table.filter_error && hide.checked);
    clear.hidden = !grouping;
    clear.onclick = () => update(null, false);
    hide.parentElement.hidden = !grouping;
    hide.checked = !!grouping?.hide_empty;
    hide.disabled = !!table.filter_error && !hide.checked;
    hide.onchange = () => {
        const wanted = hide.checked;
        hide.checked = !!grouping?.hide_empty;
        if (grouping && !(wanted && table.filter_error)) update(grouping.field, wanted);
    };
    edit.hidden = !grouping || !!table.gallery;
    edit.textContent = flat ? "返回分组" : "平铺编辑";
    edit.setAttribute("aria-pressed",String(flat));
    edit.onclick = toggleFlat;
    const hints = [];
    if (table.group_error) hints.push("已平铺显示。" + table.group_error);
    else if (grouping) {
        hints.push(flat ? "平铺编辑当前视图，保存后按最新选项重新分组。"
            : "按「" + (grouping.name || "未命名字段") + "」分组，只读。多选行可出现在多个组中。");
    }
    if (grouping && table.filter_error) hints.push("暂不能启用隐藏空组。");
    notice.textContent = hints.join(" ");
    notice.hidden = !hints.length;
}

function heading(group, key, count, table, folded, toggle) {
    const head = document.createElement(table.gallery ? "div" : "tr");
    head.className = "av-group";
    head.dataset.group = key;
    head.dataset.empty = String(group.empty);
    const button = document.createElement("button");
    button.className = "av-group-fold";
    button.setAttribute("aria-expanded", String(!folded));
    button.title = (folded ? "展开" : "折叠") + (group.id ? "" : "（仅本次查看）");
    const label = document.createElement("span");
    label.textContent = group.empty ? "未设置" : group.label;
    const total = document.createElement("span");
    total.textContent = String(count);
    button.append(label, total);
    button.onclick = toggle;
    if (table.gallery) head.append(button);
    else {
        const cell = document.createElement("th");
        cell.colSpan = Math.max(1,table.columns.length);
        cell.append(button);
        head.append(cell);
    }
    return head;
}

// An mSelect row can appear in several groups. Each occurrence needs its
// own DOM (including a live cover element), while sharing the row's data.
export function groupRenderer(table, nodes, build, fold, redraw) {
    const rows = new Map(nodes.map(node => [node.row.id, node]));
    const sections = table.grouping.groups.flatMap((group, i) => {
        if (group.hidden) return [];
        const members = group.rows.map(id => rows.get(id)).filter(Boolean);
        return [{group, key:group.id || "temporary-" + i, folded:group.folded, members, cache:new Map()}];
    });
    return (term, matches, compare) => {
        const elements = document.createDocumentFragment(), ids = new Set();
        const matched = term && new Set(nodes.filter(matches));
        for (const section of sections) {
            const {group, key, members, cache, folded} = section;
            const visible = matched ? members.filter(node => matched.has(node)) : members;
            if (term && !visible.length) continue;
            elements.append(heading(group,key,visible.length,table,folded,() => {
                if (group.id) return fold(group.id, !folded);
                section.folded = !folded;
                redraw();
            }));
            const ordered = !folded && compare ? visible.slice().sort(compare) : visible;
            for (const node of ordered) {
                const id = node.row.id;
                ids.add(id);
                if (folded) continue;
                if (!cache.has(id)) {
                    const element = build(node);
                    element.dataset.group = key;
                    cache.set(id, element);
                }
                elements.append(cache.get(id));
            }
        }
        return {elements, count:ids.size};
    };
}
