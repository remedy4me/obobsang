// Persist the kernel's original operator names. Only offer combinations
// revalidated for the current relation and destination field in Rust.
const names = new Map([
    ["","显示原值"], ["Unique values","显示唯一值"],
    ["Count all","全部计数"], ["Count values","值计数"],
    ["Count unique values","唯一值计数"], ["Count empty","空值计数"],
    ["Count not empty","非空值计数"], ["Percent empty","空值占比"],
    ["Percent not empty","非空值占比"], ["Percent unique values","唯一值占比"],
    ["Sum","求和"], ["Average","平均值"], ["Median","中位数"],
    ["Min","最小值"], ["Max","最大值"], ["Range","极差 / 日期跨度"],
    ["Earliest","最早日期"], ["Latest","最晚日期"],
    ["Checked","已勾选计数"], ["Unchecked","未勾选计数"],
    ["Percent checked","已勾选占比"], ["Percent unchecked","未勾选占比"]
]);

export function operatorOption(op) { return new Option(names.get(op) ?? op, op); }

export function rollupControls(table, ready, save) {
    const open = document.getElementById("tableRollupOpen");
    const fields = table.columns.filter(column => column.rollup);
    open.hidden = !fields.length;
    open.disabled = false;
    open.onclick = () => {
        if (!open.hidden && ready() && !document.getElementById("avRollupDialog")) edit(fields, save);
    };
}

function edit(fields, save) {
    const panel = document.createElement("dialog");
    panel.id = "avRollupDialog";
    panel.setAttribute("aria-labelledby","avRollupTitle");
    panel.innerHTML = `<h3 id="avRollupTitle">汇总方式</h3>
        <label>汇总字段<select id="avRollupField"></select></label>
        <div id="avRollupTarget"></div>
        <label>运算<select id="avRollupOperator" aria-describedby="avRollupHint"></select></label>
        <p id="avRollupHint">更改适用于本数据库的所有视图。保留已有的关联和汇总筛选。</p>
        <div id="avRollupError" role="alert"></div>
        <div class="row"><button id="avRollupCancel">取消</button>
          <button id="avRollupSave" disabled>保存汇总方式</button></div>`;
    const $ = suffix => panel.querySelector("#avRollup" + suffix);
    const field = $("Field"), operator = $("Operator"), apply = $("Save"), error = $("Error");
    field.replaceChildren(...fields.map(c => new Option(c.name || c.id, c.id)));
    const current = () => fields[field.selectedIndex].rollup;
    field.onchange = () => {
        const config = current();
        $("Target").textContent = (config.target_name || "未命名数据库") + " › " +
            (config.target_field || "未命名字段") + (config.filtered ? " · 已筛选" : "");
        operator.replaceChildren(...config.operators.map(operatorOption));
        operator.value = config.operator;
        apply.disabled = true;
        error.textContent = "";
    };
    operator.onchange = () => {
        apply.disabled = operator.value === current().operator;
        error.textContent = "";
    };
    $("Cancel").onclick = () => panel.close();
    panel.oncancel = e => { if (panel.inert) e.preventDefault(); };
    panel.onclose = () => panel.remove();
    apply.onclick = async () => {
        if (panel.inert || apply.disabled) return;
        panel.inert = true;
        try {
            await save({field:field.value, operator:operator.value, target_revision:current().target_revision});
            panel.close();
        } catch (reason) {
            error.textContent = String(reason);
        } finally {
            panel.inert = false;
        }
    };
    field.onchange();
    document.body.append(panel);
    panel.showModal();
}
