import {parseTree,positions,canMove,move,collectTree,limit,maxDepth} from "./av-filter-tree.js";
import {dateEditor, dateSupported, describeDate} from "./av-filter-date.js";

// The native filter tree is persisted per view. The keyword box in table.js
// only narrows its result locally, and is never included in this payload.
const empty = ["Is empty", "Is not empty"];
const text = ["Contains", "Does not contains", "=", "!=", "Starts with", "Ends with", ...empty];
const exact=["Contains any item","Does not contain any item"];
const quantifiers={Any:"任一值",All:"全部值",None:"没有值满足"};
const operators = new Map([
    ...["block", "text", "url", "email", "phone"].map(type => [type, text]),
    ["relation",[...exact,"Contains","Does not contains",...empty]],
    ["number", ["=", "!=", ">", ">=", "<", "<=", ...empty]],
    ["date", ["=", ">", ">=", "<", "<=", "Is between", ...empty]],
    ["select", ["=", "!=", ...empty]],
    ["mSelect", ["Contains", "Does not contains", ...empty]],
    ["checkbox", ["=", "!=", "Is true", "Is false"]]
]);
const labels = {
    "Contains any item":"关联任一条目","Does not contain any item":"未关联其中任何条目",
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

function unwrap(rule,field){
    if(!field?.aggregate || !rule)return rule;
    const {quantifier,value,...rest}=rule;
    const items=value?.rollup?.contents;
    if(![undefined,"",...Object.keys(quantifiers)].includes(quantifier) ||
        !only(value,["type","rollup"]) || value.type!=="rollup" ||
        !only(value.rollup,["contents"]) || !Array.isArray(items) || items.length!==1)return null;
    return {...rest,value:items[0]};
}

function supported(raw, field) {
    const rule=unwrap(raw,field);
    if(!rule)return false;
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
    if(kind==="relation"){
        if(!only(part,["blockIDs","contents"]) ||
           part.contents!=null && (!Array.isArray(part.contents)||part.contents.length))return false;
        const ids=part.blockIDs??[];
        if(!Array.isArray(ids))return false;
        if(unary(operator))return ids.length===0;
        if(!exact.includes(operator))return ids.length===1 && validText(ids[0]);
        return ids.length>0&&new Set(ids).size===ids.length&&ids.every(id=>field.items.has(id));
    }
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

function el(tag, className, content) {
    const node = document.createElement(tag);
    if (className) node.className = className;
    if (content != null) node.textContent = content;
    return node;
}

function optionsEditor(host, names, initial, items) {
    const chosen = new Set(items?initial:initial.map(option => option.content));
    const label=id=>items?(items.get(id)||"未命名")+" · "+id:id;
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
            item.append(box, label(name));
            list.append(item);
        }
        count += 50;
        more.hidden = count >= visible.length;
    }
    more.onclick = append;
    if (items || names.length > 50) {
        const search = el("input");
        search.type = "search";
        search.placeholder = items?"查找关联标题或 ID":"查找选项";
        search.oninput = () => {
            const term = search.value.toLocaleLowerCase();
            visible = names.filter(name => label(name).toLocaleLowerCase().includes(term));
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
        if(items)return {relation:{blockIDs:[...chosen],contents:[]}};
        return {mSelect:Array.from(chosen,content => ({content}))};
    };
}

function valueEditor(host, field, operator, initial) {
    host.replaceChildren();
    const {kind, options = []} = field;
    if(kind==="relation"){
        if(empty.includes(operator))return ()=>({});
        const ids=initial?.relation?.blockIDs??[];
        if(exact.includes(operator))return optionsEditor(host,[...field.items.keys()],ids,field.items);
        const keyword=el("input","av-filter-value");
        keyword.placeholder="输入关联条目的标题关键词";
        keyword.setAttribute("aria-label","关联标题关键词");
        keyword.value=ids[0]??"";
        host.append(keyword);
        return ()=>{
            if(!validText(keyword.value))throw Error("请输入关联标题关键词，最多 4096 字节。");
            return {relation:{blockIDs:[keyword.value],contents:[]}};
        };
    }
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

function edit(fields, root, save, preview, total) {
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
        </select><button id="avFilterAdd">＋ 添加条件</button><button id="avFilterAddGroup">＋ 条件组</button>
          <small id="avFilterUsage"></small></div>
        <div id="avFilterRules"></div><div id="avFilterError" role="alert"></div>
        <div class="row"><button id="avFilterClear">清空条件</button>
          <small role="status" id="avFilterResult"></small><button id="avFilterPreview">预览匹配</button>
          <button id="avFilterCancel">取消</button><button id="avFilterApply">保存筛选</button></div>`;
    const $ = name => panel.querySelector("#avFilter" + name);
    const error=$("Error"), result=$("Result");
    const choices = [...fields.values()];
    const invalidate=()=>{result.textContent=error.textContent="";};
    panel.addEventListener("input",invalidate,true);
    panel.addEventListener("change",invalidate,true);
    function makeLeaf(node) {
        const rule=node.rule;
        const row = el("div","av-filter-rule");
        const field = el("select","av-filter-field");
        const op = el("select","av-filter-op");
        const value = el("div","av-filter-input");
        field.setAttribute("aria-label","筛选字段");
        op.setAttribute("aria-label","比较方式");
        for (const item of choices) field.append(new Option(item.name || item.kind,item.id));
        const operation=el("div","av-filter-operation");
        const quantifier=el("select","av-filter-quantifier");
        quantifier.setAttribute("aria-label","汇总值的匹配范围");
        const hint=el("small",null,"按原版比较汇总值数量与关联数，单个汇总结果可能同时匹配任一为空与任一非空。");
        operation.append(quantifier,op,hint);
        let collect, previous, date;
        function choose(initial) {
            const spec=fields.get(field.value),{kind}=spec;
            initial=unwrap(initial,spec);
            quantifier.hidden=!spec.aggregate;
            const options=Object.entries(quantifiers).map(([value,label])=>new Option(label,value));
            if(spec.aggregate&&initial&&!rule.quantifier)options.unshift(new Option("原版默认（无量词）",""));
            quantifier.replaceChildren(...options);
            if(spec.aggregate&&initial)quantifier.value=rule.quantifier??"";
            const ops=available(kind,initial?.operator).filter(o=>!exact.includes(o)||spec.items?.size);
            op.replaceChildren(...ops.map(key => new Option(labels[key] || key,key)));
            if (initial) op.value = initial.operator;
            hint.hidden=quantifier.hidden||!empty.includes(op.value);
            previous = op.value;
            date = kind === "date" ? dateEditor(value,initial) : null;
            if (date) date.update(op.value);
            else collect = valueEditor(value,fields.get(field.value),op.value,initial?.value);
        }
        field.onchange = () => choose();
        op.onchange = () => {
            if (date) date.update(op.value);
            else if (unary(previous) || unary(op.value) || exact.includes(previous)!==exact.includes(op.value))
                collect = valueEditor(value,fields.get(field.value),op.value);
            hint.hidden=quantifier.hidden||!empty.includes(op.value);
            previous = op.value;
        };
        if (rule) field.value = rule.column;
        choose(rule);
        row.append(field,operation,value);
        node.el=row;
        function read() {
            const input = date ? date.read() : {value:{type:fields.get(field.value).kind,...collect()}};
            const leaf = {column:field.value,operator:op.value,...input};
            if(fields.get(field.value).aggregate){
                leaf.value={type:"rollup",rollup:{contents:[leaf.value]}};
                if(quantifier.value)leaf.quantifier=quantifier.value;
            }
            if (rule?.valueSource !== undefined && field.value === rule.column) leaf.valueSource = rule.valueSource;
            return leaf;
        }
        // Editing another branch or moving a node must not round dates or
        // rewrite the representation of a previously stored operand.
        const baseline=rule?JSON.stringify(read()):null;
        node.read=()=>{
            try {
                const leaf=read();
                return rule && JSON.stringify(leaf)===baseline ? rule : leaf;
            }catch(e){row.scrollIntoView({block:"nearest"});throw e;}
        };
    }
    function makeNode(node){
        if(node.children){
            const group=el("div","av-filter-branch");
            const header=el("div","row av-filter-header");
            const mode=el("select","av-filter-mode");
            mode.setAttribute("aria-label","子组组合方式");
            mode.append(new Option("满足全部条件","and"),new Option("满足任一条件","or"));
            const list=el("div","av-filter-children");
            Object.assign(node,{el:group,list,modeSelect:mode,
                label:el("strong","av-filter-label"),add:el("button","av-filter-add","＋ 条件"),
                addGroup:el("button","av-filter-add-group","＋ 子组")});
            header.append(node.label,mode,node.add,node.addGroup);
            group.append(header,list);
            bindGroup(node);
        }else makeLeaf(node);
        const actions=el("div","row av-filter-actions");
        const up=el("button","av-filter-up","↑"), down=el("button","av-filter-down","↓");
        up.title="上移"; down.title="下移";
        up.setAttribute("aria-label","上移");
        down.setAttribute("aria-label","下移");
        const to=el("select","av-filter-move");
        to.setAttribute("aria-label","移动到其他组");
        const remove=el("button","av-filter-delete",node.children?"移除组":"移除");
        actions.append(up,down,to,remove);
        Object.assign(node,{up,down,to,remove});
        if(node.children)node.el.firstElementChild.append(actions);
        else node.el.append(actions);
        remove.onclick=()=>{
            if(node.children?.length&&!confirm("移除此条件组和组内所有条件？"))return;
            const {parent,index}=positions(root).get(node);
            parent.children.splice(index,1);
            node.el.remove();
            update();
        };
        function relocate(target,index){
            if(!move(root,node,target,index))return;
            update();
            node.el.scrollIntoView({block:"nearest"});
        }
        function nudge(by){
            const {parent,index}=positions(root).get(node);
            relocate(parent,index+by);
        }
        up.onclick=()=>nudge(-1);
        down.onclick=()=>nudge(1);
        to.onchange=()=>{
            const pair=[...positions(root)].find(([,p])=>("g"+p.path)===to.value);
            if(pair)relocate(pair[0]);
        };
    }
    function bindGroup(node){
        node.modeSelect.value=node.mode;
        node.modeSelect.onchange=()=>{node.mode=node.modeSelect.value;invalidate();};
        node.children.forEach(makeNode);
        function add(child){
            node.children.push(child);
            makeNode(child);
            update();
            child.el.scrollIntoView({block:"nearest"});
        }
        node.add.onclick=()=>add({});
        node.addGroup.onclick=()=>add({mode:"and",children:[{}]});
    }
    function update(){
        invalidate();
        const map=positions(root);
        const groups=[...map].filter(([node])=>node.children);
        const leaves=map.size-groups.length;
        $("Usage").textContent=leaves+" / "+limit+" 条条件";
        $("Clear").disabled=root.modeSelect.disabled=!root.children.length;
        $("Apply").textContent=root.children.length?"保存筛选":"清空并保存";
        for(const [node,position] of map){
            const {parent,depth,index,path}=position;
            if(node.children){
                node.add.disabled=leaves>=limit;
                node.addGroup.disabled=node.add.disabled||depth>=maxDepth||groups.length>=limit;
                node.addGroup.title=depth>=maxDepth?"最多支持四级条件组":"添加子组";
                if(node===root)continue;
                node.label.textContent="组 "+path;
            }
            node.el.dataset.path=path;
            node.up.disabled=index===0;
            node.down.disabled=index===parent.children.length-1;
            node.to.replaceChildren(new Option("移至…",""));
            for(const [target,p] of groups){
                if(target!==parent && canMove(map,node,target)){
                    node.to.add(new Option(p.path?"组 "+p.path:"最外层","g"+p.path));
                }
            }
            node.to.hidden=node.to.options.length===1;
            // Reparent existing controls, including any incomplete input.
            if(parent.list.children[index]!==node.el)
                parent.list.insertBefore(node.el,parent.list.children[index]??null);
        }
    }
    Object.assign(root,{list:$("Rules"),modeSelect:$("Mode"),add:$("Add"),addGroup:$("AddGroup")});
    if(!root.children.length)root.children.push({});
    bindGroup(root);
    update();
    $("Clear").onclick=()=>{
        root.children=[];
        root.mode=root.modeSelect.value="and";
        root.list.replaceChildren();
        update();
    };
    function close(){panel.close();panel.remove();}
    $("Cancel").onclick=()=>{if(!panel.inert)close();};
    panel.oncancel=event=>{if(panel.inert)event.preventDefault();};
    panel.onclose=()=>panel.remove();
    async function submit(commit){
        if(panel.inert||!panel.open)return;
        invalidate();
        try {
            const filters=collectTree(root);
            panel.inert=true;
            panel.setAttribute("aria-busy","true");
            if(commit){
                await save(filters);
                close();
            }else{
                const count=await preview(filters);
                result.textContent="匹配 "+count+" / "+total+" 行";
            }
        }catch(reason){error.textContent=String(reason);}
        finally{panel.inert=false;panel.setAttribute("aria-busy","false");}
    }
    $("Preview").hidden=!preview;
    $("Preview").onclick=()=>submit(false);
    $("Apply").onclick=()=>submit(true);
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
    if(value?.type==="rollup"){
        const inner=value.rollup?.contents?.[0];
        return (quantifiers[rule.quantifier]||"默认")+" · "+describe({...rule,value:inner});
    }
    if(value?.type==="relation")return op+" "+brief((value.relation?.blockIDs??[]).join("、"));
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

export function filterControls(table, ready, save, preview) {
    const open = document.getElementById("tableFilterOpen");
    const notice = document.getElementById("tableFilterNotice");
    const fields=new Map();
    for(const field of table.filter_fields||[]){
        const kind=field.linked?.kind??field.kind;
        if(!operators.has(kind))continue;
        const aggregate=field.kind==="rollup";
        const items=new Map((field.linked?.items??[]).map(row=>[row.id,row.label]));
        fields.set(field.id,{...field,kind,items,aggregate,
            name:field.name+(aggregate?" · 汇总":kind==="relation"?" · 关联":"")});
    }
    const draft=()=>parseTree(table.filters??[],rule=>supported(rule,fields.get(rule.column)));
    const config=draft();
    const locked = !table.can_edit_filters || !config || !!table.filter_error || !fields.size;
    const viewOnly = locked && table.has_filters && !table.filter_error;
    open.hidden = !table.view || (!fields.size && !table.has_filters && !table.filter_error);
    open.disabled = locked && !viewOnly;
    open.textContent = viewOnly ? "查看筛选" : "视图筛选";
    open.setAttribute("aria-pressed", String(!!table.has_filters && !table.filter_error));
    open.onclick = () => {
        if (viewOnly) inspect(table,fields);
        else if (!locked && ready()) edit(fields,draft(),save,preview,table.total_rows);
    };
    const message = [];
    if (table.filter_error) message.push("原视图筛选未应用，保留全部行。" + table.filter_error);
    else if (table.has_filters) message.push("视图筛选 · " + table.rows.length + " / " + table.total_rows + " 行");
    if (!config && !table.filter_error) message.push("此筛选包含无法编辑的规则或扩展设置，已保留原配置。");
    else if (!open.hidden && locked && !table.filter_error) message.push("当前视图的筛选规则只读。");
    notice.textContent = message.join(" ");
    notice.hidden = !message.length;
}
