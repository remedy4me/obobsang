const $ = id => document.getElementById(id);
const fields = {name:"attrName", alias:"attrAlias", memo:"attrMemo"};
const kinds = {
    NodeDocument:"文档", NodeHeading:"标题", NodeParagraph:"段落", NodeList:"列表",
    NodeListItem:"列表项", NodeBlockquote:"引用", NodeTable:"表格", NodeCodeBlock:"代码",
    NodeAttributeView:"数据库", NodeMathBlock:"公式", NodeSuperBlock:"超级块",
};

export function attributeEditor(api, onSaved) {
    const panel = document.createElement("dialog");
    panel.id = "attributeEditor";
    panel.setAttribute("aria-labelledby","attrHeading");
    panel.innerHTML = `
        <div class="row"><h3 id="attrHeading">文档与块属性</h3><button id="attrClose">关闭</button></div>
        <label>目标<select id="attrTarget"></select></label>
        <small id="attrId"></small>
        <label>命名<textarea rows="1" id="attrName"></textarea></label>
        <label>别名<textarea rows="1" id="attrAlias" placeholder="多个别名使用英文逗号分隔"></textarea></label>
        <label>备注<textarea rows="3" id="attrMemo"></textarea></label>
        <div class="row"><strong>自定义属性</strong><button id="attrAdd">＋ 添加属性</button></div>
        <div id="attrCustom"></div>
        <p id="attrError" role="alert"></p>
        <div class="row"><small>切换目标保留草稿，一次保存全部修改</small><button id="attrSave">保存属性</button></div>`;
    document.body.append(panel);
    let key, targets, current, pending = false, saved = false;
    const drafts = new Map();

    function addCustom(name = "", value = "") {
        const row = document.createElement("div");
        row.className = "row";
        const input = document.createElement("input");
        input.className = "attrKey";
        input.placeholder = "属性名";
        input.setAttribute("aria-label", "属性名，不含 custom- 前缀");
        input.value = name;
        const area = document.createElement("textarea");
        area.className = "attrValue";
        area.rows = 1;
        area.placeholder = "属性值";
        area.setAttribute("aria-label","属性值");
        area.value = value;
        const remove = document.createElement("button");
        remove.textContent = "移除";
        remove.onclick = () => row.remove();
        row.append("custom-", input, area, remove);
        $("attrCustom").append(row);
        return input;
    }

    function render(index) {
        current = index;
        const entry = targets[index];
        const values = drafts.get(index) ?? entry.values;
        $("attrId").textContent = entry.block;
        $("attrTarget").selectedIndex = index;
        $("attrError").textContent = "";
        for (const [name, id] of Object.entries(fields)) $(id).value = values[name] || "";
        $("attrCustom").replaceChildren();
        for (const [name, value] of Object.entries(values)) {
            if (name.startsWith("custom-")) addCustom(name.slice(7), value);
        }
    }

    function remember() {
        const values = {};
        for (const [name, id] of Object.entries(fields)) values[name] = $(id).value;
        for (const row of $("attrCustom").children) {
            const suffix = row.querySelector(".attrKey").value.trim().toLowerCase();
            const value = row.querySelector(".attrValue").value;
            if (!suffix && !value) continue;
            if (!/^[a-z][a-z0-9-]{0,127}$/.test(suffix)) {
                throw Error("属性名以英文字母开头，只能包含英文字母、数字和连字符");
            }
            const name = "custom-" + suffix;
            if (name in values) throw Error("自定义属性名重复");
            values[name] = value;
        }
        drafts.set(current, values);
    }

    function changes() {
        remember();
        const edits = [];
        for (const [index, draft] of drafts) {
            const entry = targets[index];
            const values = {};
            for (const name of new Set([...Object.keys(entry.values), ...Object.keys(draft)])) {
                if ((draft[name] ?? "") !== (entry.values[name] ?? "")) values[name] = draft[name] || null;
            }
            if (Object.keys(values).length) edits.push({block:entry.block, values});
        }
        return edits;
    }

    $("attrTarget").onchange = () => {
        try {
            remember();
            render($("attrTarget").selectedIndex);
        } catch (e) {
            $("attrTarget").selectedIndex = current;
            $("attrError").textContent = String(e);
        }
    };
    $("attrAdd").onclick = () => addCustom().focus();
    $("attrSave").onclick = async () => {
        if (pending) return;
        pending = panel.inert = true;
        try {
            const edits = saved ? [] : changes();
            if (edits.length) {
                key.revision = await api("save_attributes", {...key, changes:edits});
                saved = true;
                drafts.clear();
            }
            if (saved) await onSaved(key.id);
            panel.close();
        } catch (e) {
            if (saved) {
                for (const control of panel.querySelectorAll("textarea,input,select,#attrAdd,#attrCustom button")) control.disabled = true;
                $("attrSave").textContent = "重新加载";
            }
            $("attrError").textContent = (saved ? "保存成功，刷新失败。" : "") + String(e);
        } finally {
            pending = panel.inert = false;
        }
    };
    $("attrClose").onclick = () => {
        if (pending) return;
        let dirty = true;
        try { dirty = changes().length > 0; } catch { /* Invalid fields are also drafts. */ }
        if (saved || !dirty || confirm("放弃尚未保存的属性修改？")) panel.close();
    };
    panel.oncancel = event => {
        event.preventDefault();
        $("attrClose").click();
    };
    panel.onkeydown = event => {
        if (event.ctrlKey || event.metaKey) {
            event.stopPropagation();
            if (event.key.toLowerCase() === "s") {
                event.preventDefault();
                $("attrSave").click();
            }
        }
    };
    return async identity => {
        key = identity;
        saved = false;
        $("attrSave").textContent = "保存属性";
        for (const control of panel.querySelectorAll(":disabled")) control.disabled = false;
        targets = await api("attributes", key);
        if (!targets.length) throw Error("当前文档没有可编辑的块属性");
        drafts.clear();
        const options = document.createDocumentFragment();
        for (const entry of targets) {
            options.append(new Option((kinds[entry.kind] || entry.kind) + " · " + (entry.preview || entry.block), entry.block));
        }
        $("attrTarget").replaceChildren(options);
        render(0);
        panel.showModal();
    };
}
