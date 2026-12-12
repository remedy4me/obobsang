export const $ = id => document.getElementById(id);
export const weekdays = [..."日一二三四五六"];

export function popup(heading, action) {
    const panel = document.createElement("dialog");
    panel.className = "visual-form";
    panel.innerHTML = `<form>
        <h3 id="visualHeading"></h3>
        <div class="visual-fields"></div>
        <p id="visualError" role="alert"></p>
        <div class="row"><button type="button" id="visualCancel">取消</button>
            <button type="submit" id="visualApply"></button></div>
    </form>`;
    panel.setAttribute("aria-labelledby","visualHeading");
    document.body.append(panel);
    $("visualHeading").textContent = heading;
    const apply = $("visualApply");
    apply.textContent = action;
    const form = panel.querySelector("form"), fields = panel.querySelector(".visual-fields");
    const cancel = () => {
        if (!form.inert && (!panel.dirty?.() || confirm("放弃尚未保存的卡片修改？"))) panel.close();
    };
    $("visualCancel").onclick = cancel;
    panel.oncancel = event => { event.preventDefault(); cancel(); };
    panel.onclose = () => panel.remove();
    function add(label, node, id) {
        if (id) node.id = "visual"+id;
        const wrapper = document.createElement("label");
        const title = document.createElement("span");
        title.textContent = label;
        wrapper.append(title,node);
        fields.append(wrapper);
        return node;
    }
    function choose(label,id,options,value) {
        const node = add(label,document.createElement("select"),id);
        for (const [key,name] of options) node.add(new Option(name,String(key)));
        if (value!=null && options.some(([key])=>key===value)) node.value = String(value);
        return node;
    }
    function input(label,id,value,type="text") {
        const node = add(label,document.createElement("input"),id);
        node.type = type;
        if (type==="checkbox") node.checked = value;
        else node.value = value ?? "";
        return node;
    }
    async function submit(op) {
        if (form.inert) return;
        form.inert = true;
        try { await op(); panel.close(); }
        catch (reason) { $("visualError").textContent = String(reason); }
        finally { form.inert = false; }
    }
    function show(op) {
        form.onsubmit = event => {
            event.preventDefault();
            if (!apply.disabled) submit(op);
        };
        panel.showModal();
    }
    return {panel,fields,apply,add,choose,input,show,submit};
}

export function visualControls(table, ready, save) {
    const create = $("tableVisualNew"), edit = $("tableVisualSettings");
    create.disabled = !table.can_add_view || !table.fields.length;
    edit.hidden = !table.visual;
    edit.disabled = !table.visual?.can_edit;
    create.onclick = () => { if (ready()) settings(table, null, save); };
    edit.onclick = () => { if (ready()) settings(table,table.visual,save); };
}

function settings(table,current,save) {
    const ui = popup(current?"视图设置":"新建视图",current?"保存":"创建");
    const kind = ui.choose("类型","Kind",[["kanban","看板"],["calendar","日历"]],current?.kind);
    kind.disabled = !!current;
    const name = ui.input("名称","Name",current?.name || "看板");
    name.required = true;
    name.maxLength = 256;
    let config;
    function render() {
        while (ui.fields.lastChild !== name.parentElement) ui.fields.lastChild.remove();
        const board = kind.value === "kanban", cal = current?.calendar;
        const eligible = board ? table.group_fields : table.fields.filter(f=>["date","created","updated"].includes(f.kind));
        const fields = eligible.map(f=>[f.id,f.name || f.id]);
        fields.push(["", board?"＋ 新建状态字段":"＋ 新建日期字段"]);
        const field = ui.choose(board?"分组字段":"日期字段","Binding",fields,current && (board?table.grouping?.field:cal.date));
        const fresh = ui.input("新字段名","NewField",board?"状态":"日期");
        fresh.maxLength = 128;
        const hint = document.createElement("small");
        hint.textContent = board?"自动添加待办、进行中、已完成三个状态。":"使用系统本地时区。";
        ui.fields.append(hint);
        field.onchange = () => {
            hint.hidden = fresh.parentElement.hidden = fresh.disabled = !!field.value;
            fresh.required = !field.value;
        };
        field.onchange();
        const labels = ui.input("显示字段名","Labels",board?current?.cards.show_labels:cal?.labels,"checkbox");
        if (board) {
            const width = ui.input("列宽（像素）","Width",current?.cards.width ?? 260,"number");
            width.required = true;
            width.min = 140;
            width.max = 600;
            const fill = ui.input("列背景跟随选项色","Fill",current?.fill,"checkbox");
            const hide = ui.input("隐藏没有卡片的列","Hide",current && table.grouping?.hide_empty,"checkbox");
            const empty = ui.input("显示空字段","Empty",current?.cards.show_empty,"checkbox");
            config = () => ({field:field.value,width:+width.value,fill:fill.checked,hide_empty:hide.checked,empty:empty.checked});
        } else {
            const colors = table.fields.filter(f=>f.kind==="select").map(f=>[f.id,f.name||f.id]);
            if (cal?.color && !colors.some(([id])=>id===cal.color)) colors.push([cal.color,"原绑定字段（不可用）"]);
            const color = ui.choose("事件颜色","Color",[["","默认"],...colors],cal?.color);
            if (current?.conditional) {
                color.replaceChildren(new Option("已使用原版条件颜色设置",cal.color));
                color.disabled = true;
            }
            const start = ui.choose("一周开始于","WeekStart",weekdays.map((v,i)=>[i,"星期"+v]),cal?.week_start ?? 1);
            const limit = ui.choose("每日显示","Limit",[[0,"自动"],[3,"3 条"],[5,"5 条"],[10,"10 条"],[-1,"全部"]],cal?.row_limit);
            config = () => ({date:field.value,color:color.value,week_start:+start.value,row_limit:+limit.value});
        }
        const layout = config;
        config = () => ({kind:kind.value,labels:labels.checked,new_field:field.value?null:fresh.value.trim(),...layout()});
    }
    kind.onchange = () => {
        if (!name.value || ["看板","日历"].includes(name.value)) name.value = kind.selectedOptions[0].text;
        render();
    };
    render();
    ui.show(() => save("configure_visual",{view:current?table.view:null,name:name.value.trim(),config:config()},"视图"));
}
