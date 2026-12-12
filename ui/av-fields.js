import {operatorOption} from "./av-rollups.js";

const labels = new Map([
    ["text","文本"],["number","数字"],["checkbox","复选框"],["date","日期"],
    ["select","单选"],["mSelect","多选"],["url","网址"],["email","邮箱"],
    ["phone","电话"],["relation","关联"],["rollup","汇总"]
]);
const types = new Map([...labels,["block","主键"],["mAsset","资源"],["template","模板"],
    ["created","创建时间"],["updated","更新时间"]]);
const fieldName = f => f.name || f.id;

export function fieldControls(table, ready, load, save, review) {
    const open = document.getElementById("tableFieldsOpen");
    open.hidden = !table.fields?.length;
    open.disabled = false;
    open.onclick = () => {
        if (!open.hidden && ready() && !document.getElementById("avFieldsDialog")) {
            manage(table.fields, load, save, review);
        }
    };
}

function manage(fields, load, save, review) {
    const dialog = document.createElement("dialog");
    dialog.id = "avFieldsDialog";
    dialog.setAttribute("aria-labelledby","avFieldsTitle");
    dialog.innerHTML = `<header class="row"><h3 id="avFieldsTitle">字段管理</h3>
        <button id="avFieldsNew">＋ 新建字段</button></header>
        <section id="avFieldsLayout">
            <p>字段名在所有视图中生效。顺序和显示状态只改变当前视图。</p>
            <div id="avFieldsRows"></div>
        </section>
        <section id="avFieldsCreate" hidden>
            <p>新字段将加入此数据库的所有视图。</p>
            <label>名称<input id="avFieldsName" maxlength="256" placeholder="字段名称"></label>
            <label>类型<select id="avFieldsKind"></select></label>
            <div id="avFieldsLink" hidden>
                <label>目标数据库<select id="avFieldsTarget"></select></label>
                <label class="av-field-back"><input type="checkbox" id="avFieldsTwoWay">同时在目标库创建反向关联</label>
                <label id="avFieldsReverse" hidden>反向字段名<input id="avFieldsBack" maxlength="256"></label>
            </div>
            <div id="avFieldsSummary" hidden>
                <label>通过关联<select id="avFieldsRelation"></select></label>
                <label>目标字段<select id="avFieldsColumn"></select></label>
                <label>汇总方式<select id="avFieldsOperator"></select></label>
            </div>
            <p id="avFieldsHint" role="status"></p>
        </section>
        <div id="avFieldsError" role="alert"></div>
        <footer class="row"><button id="avFieldsCancel">取消</button>
        <button id="avFieldsSave" disabled>保存修改</button></footer>`;
    const $ = key => dialog.querySelector("#avFields" + key);
    const list = $("Rows"), toggle = $("New"), apply = $("Save"), error = $("Error");
    const name = $("Name"), kind = $("Kind"), hint = $("Hint"), target = $("Target");
    const relation = $("Relation"), column = $("Column"), operator = $("Operator");
    const twoWay = $("TwoWay"), back = $("Back");
    const draft = fields.map(({id,name,hidden}) => ({id,name,hidden}));
    const layoutDirty = () => draft.some((f,i) => {
        const original = fields[i];
        return f.id !== original.id || f.hidden !== original.hidden || f.name !== original.name;
    });
    let creating = false, sequence = 0, destinations = [];
    function update() {
        error.textContent = "";
        if (!creating) {
            toggle.disabled = layoutDirty();
            toggle.title = toggle.disabled ? "请先保存字段修改" : "";
            apply.disabled = !toggle.disabled || draft.every(f=>f.hidden);
            if (draft.every(f=>f.hidden)) error.textContent = "请至少保留一个可见字段。";
            return;
        }
        toggle.disabled = false;
        toggle.title = "";
        apply.disabled = !name.value.trim() ||
            kind.value === "relation" && (!target.value || twoWay.checked && !back.value.trim()) ||
            kind.value === "rollup" && (!relation.value || !column.value || operator.selectedIndex < 0);
    }
    const rows = new Map();
    const ordinary=new Map([...labels].filter(([kind])=>!["relation","rollup"].includes(kind)));
    function redraw() {
        draft.forEach((f,i) => {
            const row = rows.get(f.id);
            row.querySelector(".av-field-up").disabled = i === 0;
            row.querySelector(".av-field-down").disabled = i === draft.length - 1;
            list.append(row);
        });
        update();
    }
    draft.forEach((field,i) => {
        const row = document.createElement("div");
        row.className = "av-field-row";
        row.dataset.id = field.id;
        row.innerHTML = `<label><input type="checkbox">显示</label><input type="text" maxlength="256">
            <button class="av-field-kind"></button><button class="av-field-up" aria-label="上移">↑</button>
            <button class="av-field-down" aria-label="下移">↓</button><button class="av-field-drop">删除</button>`;
        const visible = row.querySelector('input[type="checkbox"]'), input = row.querySelector('input[type="text"]');
        input.value = field.name;
        input.setAttribute("aria-label", "字段名称 · " + fieldName(field));
        visible.checked = !field.hidden;
        visible.setAttribute("aria-label", "显示 · " + fieldName(field));
        const typeButton=row.querySelector(".av-field-kind"), type=fields[i].kind;
        typeButton.disabled=!review || !ordinary.has(type);
        typeButton.title=typeButton.disabled?"此字段不支持类型转换":"预览影响并转换字段类型";
        typeButton.textContent=(types.get(type)||type)+(typeButton.disabled?"":" ▾");
        typeButton.setAttribute("aria-label","转换字段类型 · "+fieldName(field));
        visible.onchange = () => {field.hidden = !visible.checked; update();};
        input.oninput = () => {field.name = input.value; update();};
        function move(by, button) {
            const pos = draft.indexOf(field);
            draft.splice(pos,1);
            draft.splice(pos + by,0,field);
            redraw();
            row.scrollIntoView({block:"nearest"});
            (button.disabled ? input : button).focus();
        }
        row.querySelector(".av-field-up").onclick = e => move(-1,e.currentTarget);
        row.querySelector(".av-field-down").onclick = e => move(1,e.currentTarget);
        const drop=row.querySelector(".av-field-drop");
        drop.disabled=!review || !ordinary.has(type)&&type!=="template";
        drop.title=drop.disabled?"该类型暂不支持删除":"预览影响并删除字段";
        drop.setAttribute("aria-label","删除字段 · "+fieldName(field));
        drop.onclick=typeButton.onclick=event=>{
            if(event.currentTarget.disabled || dialog.inert)return;
            if(layoutDirty()){
                error.textContent="请先保存字段名、顺序和显示状态的修改。";
                return;
            }
            review(fields[i],undefined,()=>dialog.close(),event.currentTarget===typeButton?ordinary:null);
        };
        rows.set(field.id,row);
    });
    redraw();
    labels.forEach((label,value) => kind.add(new Option(label,value)));
    fields.filter(f=>f.kind === "relation").forEach(f=>relation.add(new Option(fieldName(f),f.id)));
    function showOperators() {
        const selected = destinations[0]?.columns[column.selectedIndex];
        operator.replaceChildren(...(selected?.operators || []).map(operatorOption));
        update();
    }
    async function configure() {
        const stamp = ++sequence;
        const link = kind.value === "relation", summary = kind.value === "rollup";
        $("Link").hidden = !link;
        $("Summary").hidden = !summary;
        $("Reverse").hidden = !twoWay.checked;
        hint.textContent = ["select","mSelect"].includes(kind.value) ? "创建后可在「选项管理」中添加选项。" : "";
        destinations = [];
        for (const select of [target,column,operator]) select.replaceChildren();
        update();
        if (!creating || !link && !summary) return;
        if (summary && !relation.value) {
            hint.textContent = "请先创建一个关联字段。";
            return;
        }
        hint.textContent = "正在读取目标数据库…";
        try {
            const result = await load(summary ? relation.value : null);
            if (stamp !== sequence) return;
            destinations = result;
            if (link) {
                target.replaceChildren(...result.map(f=>new Option(fieldName(f) + " · " + f.id,f.id)));
                hint.textContent = result.length ? "仅支持本工作空间共享存储中的数据库。" : "没有可用的目标数据库。";
            } else {
                const dest = result[0];
                column.replaceChildren(...dest.columns.map(f=>new Option(fieldName(f) + " · " + (types.get(f.kind) || f.kind),f.id)));
                hint.textContent = dest.columns.length ? "目标数据库 · " + fieldName(dest) : "没有可汇总的字段。";
                showOperators();
            }
            update();
        } catch (e) {
            if (stamp === sequence) hint.textContent = String(e);
        }
    }
    toggle.onclick = () => {
        creating = !creating;
        $("Create").hidden = !creating;
        $("Layout").hidden = creating;
        $("Title").textContent = creating ? "新建字段" : "字段管理";
        toggle.textContent = creating ? "返回字段列表" : "＋ 新建字段";
        apply.textContent = creating ? "创建字段" : "保存修改";
        configure();
        if (creating) name.focus();
    };
    name.oninput = back.oninput = target.onchange = operator.onchange = update;
    kind.onchange = relation.onchange = configure;
    column.onchange = showOperators;
    twoWay.onchange = () => { $("Reverse").hidden = !twoWay.checked; update(); };
    function payload() {
        if (!creating) return {action:"layout", fields:draft};
        const label = name.value.trim();
        if (kind.value === "relation") return {
            action:"relation", name:label, target:target.value,
            target_revision:destinations[target.selectedIndex].revision,
            back_name:twoWay.checked ? back.value.trim() : null
        };
        if (kind.value === "rollup") return {
            action:"rollup", name:label, relation:relation.value,
            target_revision:destinations[0].revision, column:column.value, operator:operator.value
        };
        return {action:"create",kind:kind.value,name:label};
    }
    apply.onclick = async () => {
        if (dialog.inert || apply.disabled) return;
        dialog.inert = true;
        try {
            await save(payload());
            dialog.close();
        } catch (e) {
            error.textContent = String(e);
        } finally {dialog.inert = false;}
    };
    $("Cancel").onclick = () => dialog.close();
    dialog.oncancel = e => { if (dialog.inert) e.preventDefault(); };
    dialog.onclose = () => {sequence++; dialog.remove();};
    document.body.append(dialog);
    dialog.showModal();
}
