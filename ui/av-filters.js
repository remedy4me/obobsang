import {dateEditor, dateSupported, describeDate} from "./av-filter-date.js";

// The native filter tree is persisted per view. The keyword box in table.js
// only narrows its result locally, and is never included in this payload.
const empty = ["Is empty", "Is not empty"];
const text = ["Contains", "Does not contains", "=", "!=", "Starts with", "Ends with", ...empty];
const operators = new Map([
    ...["block", "text", "url", "email", "phone"].map(type => [type, text]),
    ["number", ["=", "!=", ">", ">=", "<", "<=", ...empty]],
    ["date", ["=", ">", ">=", "<", "<=", "Is between", ...empty]],
    ["select", ["=", "!=", ...empty]],
    ["mSelect", ["Contains", "Does not contains", ...empty]],
    ["checkbox", ["=", "!=", "Is true", "Is false"]]
]);
const labels = {
    Contains:"包含", "Does not contains":"不包含", "=":"等于", "!=":"不等于",
    "Starts with":"开头是", "Ends with":"结尾是", "Is empty":"为空", "Is not empty":"不为空",
    "Is true":"已勾选", "Is false":"未勾选", "Is between":"介于"
};
const isChoice = kind => kind === "select" || kind === "mSelect";
function available(kind, saved) {
    const ops = operators.get(kind);
    // SiYuan accepts != through its API but omits it from the date picker.
    if (kind === "date" && saved === "!=") return [...ops, saved];
    // Some older views use the other selection type's operator. Keep an
    // existing condition editable without offering it on newly added rows.
    if (isChoice(kind) && !ops.includes(saved) &&
        operators.get(kind === "select" ? "mSelect" : "select").includes(saved)) return [...ops, saved];
    return ops;
}
const unary = op => empty.includes(op) || op === "Is true" || op === "Is false";
const only = (object, keys) => object && typeof object === "object" && !Array.isArray(object)
    && Object.keys(object).every(key => keys.includes(key));
const validText = value => typeof value === "string" && !!value.trim() && !/[\r\n\0]/.test(value)
    && new TextEncoder().encode(value).length <= 4096;

function supported(rule, field) {
    if (!field ||
        ![undefined, "", "stored"].includes(rule.valueSource) ||
        !available(field.kind,rule.operator).includes(rule.operator)) return false;
    const {kind, options = []} = field;
    if (kind === "date") return dateSupported(rule,only);
    if (!only(rule, ["column","operator","value","valueSource"])) return false;
    const {value, operator} = rule;
    const key = isChoice(kind) ? "mSelect" : kind;
    if (!only(value, ["type", key]) || value.type !== kind) return false;
    const part = value[key];
    if (unary(operator) && part == null) return true;
    if (isChoice(kind)) {
        return Array.isArray(part) && (unary(operator) ? !part.length : part.length > 0) &&
            part.every(option => only(option, ["content","color"]) && options.includes(option.content))
            && new Set(part.map(option => option.content)).size === part.length;
    }
    if (kind === "number") {
        return only(part, ["content","isNotEmpty","format","formattedContent"]) &&
            !part.format && !part.formattedContent &&
            (unary(operator) ? !part.isNotEmpty : part.isNotEmpty === true && Number.isFinite(part.content));
    }
    if (kind === "checkbox") return only(part, ["checked"]) && typeof part.checked === "boolean"
        && (!unary(operator) || part.checked === (operator === "Is true"));
    return only(part, ["content"]) && (unary(operator) ? !part.content : validText(part.content) && !!part.content);
}

// Represent only flat AND/OR or a list of top-level leaves (implicit AND).
// A nested or unknown condition must never disappear on the next save.
function read(table, fields) {
    const rules = table.filters ?? [];
    if (!Array.isArray(rules)) return null;
    let leaves = rules, mode = "and";
    if (rules.length === 1 && (rules[0]?.combination || rules[0]?.filters)) {
        const group = rules[0];
        if (!only(group, ["column","operator","value","combination","filters"]) ||
            group.column || group.operator || group.value != null) return null;
        mode = group.combination || "and";
        leaves = group.filters ?? [];
    }
    if (!["and","or"].includes(mode) || !Array.isArray(leaves) || leaves.length > 64 ||
        (!leaves.length && (table.has_filters || mode === "or")) ||
        leaves.some(rule => !supported(rule, fields.get(rule?.column)))) return null;
    return {mode, leaves};
}

function el(tag, className, content) {
    const node = document.createElement(tag);
    if (className) node.className = className;
    if (content != null) node.textContent = content;
    return node;
}

function optionsEditor(host, names, initial) {
    const chosen = new Set(initial.map(option => option.content));
    const list = el("div","av-filter-options");
    const summary = el("small");
    const more = el("button",null,"显示更多");
    let visible = names, count = 0;
    function update() {
        summary.textContent = "可选择多个选项 · 已选 " + chosen.size;
    }
    function append() {
        for (const name of visible.slice(count,count + 50)) {
            const item = el("label");
            const box = el("input");
            box.type = "checkbox";
            box.value = name;
            box.checked = chosen.has(name);
            box.onchange = () => {
                if (box.checked) chosen.add(name);
                else chosen.delete(name);
                update();
            };
            item.append(box, name);
            list.append(item);
        }
        count += 50;
        more.hidden = count >= visible.length;
    }
    more.onclick = append;
    if (names.length > 50) {
        const search = el("input");
        search.type = "search";
        search.placeholder = "查找选项";
        search.oninput = () => {
            const term = search.value.toLocaleLowerCase();
            visible = names.filter(name => name.toLocaleLowerCase().includes(term));
            count = 0;
            list.replaceChildren();
            list.scrollTop = 0;
            append();
        };
        host.append(search);
    }
    host.append(summary,list,more);
    update();
    append();
    return () => {
        if (!chosen.size) throw Error("请至少选择一个选项，或改用空值条件。");
        return {mSelect:Array.from(chosen,content => ({content}))};
    };
}

function valueEditor(host, field, operator, initial) {
    host.replaceChildren();
    const {kind, options = []} = field;
    if (empty.includes(operator)) {
        if (isChoice(kind)) return () => ({mSelect:[]});
        if (kind === "number") return () => ({number:{content:0,isNotEmpty:false}});
        return () => ({[kind]:{content:""}});
    }
    if (isChoice(kind)) return optionsEditor(host,options,initial?.mSelect ?? []);
    if (kind === "checkbox") {
        if (unary(operator)) return () => ({checkbox:{checked:operator === "Is true"}});
        const choice = el("select","av-filter-value");
        choice.setAttribute("aria-label","勾选状态");
        choice.append(new Option("已勾选","true"),new Option("未勾选","false"));
        choice.value = String(initial?.checkbox?.checked ?? true);
        host.append(choice);
        return () => ({checkbox:{checked:choice.value === "true"}});
    }
    const input = el("input","av-filter-value");
    const number = kind === "number";
    if (number) { input.type = "number"; input.step = "any"; }
    input.placeholder = number ? "输入数字" : "输入文字";
    input.setAttribute("aria-label",input.placeholder);
    input.value = initial?.[kind]?.content ?? "";
    host.append(input);
    return () => {
        if (number) {
            if (!Number.isFinite(input.valueAsNumber)) throw Error("请输入有效数字。");
            return {number:{content:input.valueAsNumber,isNotEmpty:true}};
        }
        if (!input.value || !validText(input.value)) throw Error("请输入非空文字，最多 4096 字节。");
        return {[kind]:{content:input.value}};
    };
}

function edit(fields, config, save) {
    if (document.getElementById("avFilterDialog")) return;
    const panel = el("dialog");
    panel.id = "avFilterDialog";
    panel.setAttribute("aria-labelledby","avFilterTitle");
    // Static controls only. Every field name, option and value is assigned
    // through textContent, Option or input.value.
    panel.innerHTML = `<h3 id="avFilterTitle">视图筛选</h3>
        <p>保存后只影响当前视图。关键词会在筛选结果中继续查找。</p>
        <div class="row"><select id="avFilterMode" aria-label="组合方式">
          <option value="and">满足全部条件</option><option value="or">满足任一条件</option>
        </select><button id="avFilterAdd">＋ 添加条件</button></div>
        <div id="avFilterRules"></div><div id="avFilterError" role="alert"></div>
        <div class="row"><button id="avFilterClear">清空条件</button>
          <button id="avFilterCancel">取消</button><button id="avFilterApply">保存筛选</button></div>`;
    const $ = name => panel.querySelector("#avFilter" + name);
    const mode = $("Mode"), list = $("Rules"), error = $("Error");
    const rules = new Map();
    const choices = [...fields.values()];
    mode.value = config.mode;
    function update() {
        error.textContent = "";
        $("Add").disabled = rules.size >= 64;
        $("Clear").disabled = mode.disabled = !rules.size;
        $("Apply").textContent = rules.size ? "保存筛选" : "清空并保存";
    }
    function add(rule) {
        if (rules.size >= 64) return;
        const row = el("div","av-filter-rule");
        const field = el("select","av-filter-field");
        const op = el("select","av-filter-op");
        const value = el("div","av-filter-input");
        const remove = el("button","av-filter-delete","移除");
        field.setAttribute("aria-label","筛选字段");
        op.setAttribute("aria-label","比较方式");
        for (const item of choices) field.append(new Option(item.name || item.kind,item.id));
        let collect, previous, date;
        function choose(initial) {
            const {kind} = fields.get(field.value);
            op.replaceChildren(...available(kind,initial?.operator).map(key => new Option(labels[key] || key,key)));
            if (initial) op.value = initial.operator;
            previous = op.value;
            date = kind === "date" ? dateEditor(value,initial) : null;
            if (date) date.update(op.value);
            else collect = valueEditor(value,fields.get(field.value),op.value,initial?.value);
        }
        field.onchange = () => choose();
        op.onchange = () => {
            if (date) date.update(op.value);
            else if (unary(previous) || unary(op.value)) collect = valueEditor(value,fields.get(field.value),op.value);
            previous = op.value;
        };
        remove.onclick = () => { rules.delete(row); row.remove(); update(); };
        if (rule) field.value = rule.column;
        choose(rule);
        row.append(field,op,value,remove);
        list.append(row);
        rules.set(row, () => {
            const input = date ? date.read() : {value:{type:fields.get(field.value).kind,...collect()}};
            const leaf = {column:field.value,operator:op.value,...input};
            if (rule?.valueSource !== undefined && field.value === rule.column) leaf.valueSource = rule.valueSource;
            return leaf;
        });
        update();
    }
    if (config.leaves.length) config.leaves.forEach(add);
    else add();
    $("Add").onclick = () => { add(); list.lastElementChild?.scrollIntoView({block:"nearest"}); };
    $("Clear").onclick = () => { rules.clear(); list.replaceChildren(); update(); };

    function close() { panel.close(); panel.remove(); }
    $("Cancel").onclick = close;
    panel.oncancel = event => { if (panel.inert) event.preventDefault(); };
    panel.onclose = () => panel.remove();
    $("Apply").onclick = async () => {
        if (panel.inert || !panel.open) return;
        error.textContent = "";
        try {
            const leaves = [];
            for (const [row, collect] of rules) {
                try { leaves.push(collect()); }
                catch (reason) { row.scrollIntoView({block:"nearest"}); throw reason; }
            }
            const filters = leaves.length ? [{column:"",operator:"",value:null,combination:mode.value,filters:leaves}] : [];
            panel.inert = true;
            panel.setAttribute("aria-busy","true");
            await save(filters);
            close();
        } catch (reason) {
            panel.inert = false;
            panel.setAttribute("aria-busy","false");
            error.textContent = String(reason);
        }
    };
    document.body.append(panel);
    panel.showModal();
}

function brief(text) {
    const s = String(text ?? "");
    return s.length <= 160 ? s : s.slice(0,160).replace(/[\uD800-\uDBFF]$/, "") + "…";
}

function describe(rule) {
    const {operator, value} = rule;
    const op = Object.hasOwn(labels, operator) ? labels[operator] : brief(operator);
    const unset = (op ? op + " " : "") + "（未设置，匹配全部行）";
    if (value?.type === "date" || rule.relativeDate) return describeDate(rule,op,unset);
    if (!value) return unset;
    if (empty.includes(operator)) return op;
    if (value.type === "checkbox") {
        const checked = operator !== "Is false" && (!value.checkbox || value.checkbox.checked);
        const state = checked ? "已勾选" : "未勾选";
        return unary(operator) ? state : op + " " + state;
    }
    if (isChoice(value.type)) {
        const items = value.mSelect;
        if (!Array.isArray(items) || !items.length) return unset;
        const names = items.slice(0,8).map(item => brief(item.content)).join("、");
        return op + " " + brief(names) + (items.length > 8 ? "…（共 " + items.length + " 项）" : "");
    }
    const part = value[value.type];
    if (value.type === "number") return part?.isNotEmpty ? op + " " + brief(part.content ?? 0) : unset;
    return part?.content?.trim() ? op + "「" + brief(part.content) + "」" : unset;
}

function inspect(table, fields) {
    if (document.getElementById("avFilterDialog")) return;
    const panel = el("dialog");
    panel.id = "avFilterDialog";
    const title = el("h3", null, "查看筛选");
    title.id = "avFilterTitle";
    panel.setAttribute("aria-labelledby", title.id);
    const tree = el("div");
    tree.id = "avFilterTree";
    tree.tabIndex = 0;
    let remaining = 256, truncated = false;
    function show(host, rules, depth) {
        for (const rule of rules) {
            if (depth > 4 || !remaining) { truncated = true; break; }
            remaining--;
            const children = Array.isArray(rule.filters) ? rule.filters : [];
            if (rule.combination || children.length) {
                const any = rule.combination === "or";
                const group = el("div", "av-filter-group");
                group.append(el("strong", null, any ? "满足任一条件" : "满足全部条件"));
                if (!children.length) group.append(el("div", null, any ? "空组，不匹配任何行" : "空组，匹配全部行"));
                show(group, children, depth + 1);
                host.append(group);
            } else {
                const name = fields.get(rule.column)?.name || rule.column || "空条件";
                const row = el("div", "av-filter-leaf");
                row.append(el("strong", null, brief(name)), el("span", null, describe(rule)));
                host.append(row);
            }
        }
    }
    const rules = Array.isArray(table.filters) ? table.filters : [];
    if (rules.length > 1) tree.append(el("strong", null, "满足全部条件"));
    show(tree, rules, 0);
    if (!rules.length) tree.append(el("p", null, "当前视图未提供筛选明细。"));
    if (truncated) tree.append(el("p", null, "仅展示部分条件，原有筛选仍完整生效。"));
    const close = el("button", null, "关闭");
    close.id = "avFilterClose";
    close.onclick = () => panel.close();
    panel.onclose = () => panel.remove();
    panel.append(title, el("p", null, "以下规则已生效，当前仅可查看。"), tree, close);
    document.body.append(panel);
    panel.showModal();
}

export function filterControls(table, ready, save) {
    const open = document.getElementById("tableFilterOpen");
    const notice = document.getElementById("tableFilterNotice");
    const fields = new Map((table.filter_fields || []).filter(f => operators.has(f.kind)).map(f => [f.id,f]));
    const config = read(table,fields);
    const locked = !table.can_edit_filters || !config || !!table.filter_error || !fields.size;
    const viewOnly = locked && table.has_filters && !table.filter_error;
    open.hidden = !table.view || (!fields.size && !table.has_filters && !table.filter_error);
    open.disabled = locked && !viewOnly;
    open.textContent = viewOnly ? "查看筛选" : "视图筛选";
    open.setAttribute("aria-pressed", String(!!table.has_filters && !table.filter_error));
    open.onclick = () => {
        if (viewOnly) inspect(table,fields);
        else if (!locked && ready()) edit(fields,config,save);
    };
    const message = [];
    if (table.filter_error) message.push("原视图筛选未应用，保留全部行。" + table.filter_error);
    else if (table.has_filters) message.push("视图筛选 · " + table.rows.length + " / " + table.total_rows + " 行");
    if (!config && !table.filter_error) message.push("当前规则包含嵌套条件或无法编辑的值，已保留原规则。");
    else if (!open.hidden && locked && !table.filter_error) message.push("当前视图的筛选规则只读。");
    notice.textContent = message.join(" ");
    notice.hidden = !message.length;
}
