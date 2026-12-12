import {localDateInput as local, dateInputMillis as stamp} from "./av-date-input.js";

function display(date, format) {
    function part(ms) {
        const raw = local(ms,date.date_only);
        const [y,m,d] = raw.slice(0,10).split("-");
        let day = raw.slice(0,10);
        if (format === "full") day = +y + "年" + +m + "月" + +d + "日";
        if (format === "month-day-year") day = [m,d,y].join("/");
        if (format === "day-month-year") day = [d,m,y].join("/");
        if (format === "year-month-day") day = [y,m,d].join("/");
        return date.date_only ? day : day + " " + raw.slice(11);
    }
    if (date.start == null) return "";
    return part(date.start) + (date.end == null ? "" : " → " + part(date.end));
}

function showEditor(column, date, apply) {
    if (document.getElementById("avDateDialog")) return;
    const panel = document.createElement("dialog");
    panel.id = "avDateDialog";
    panel.setAttribute("aria-labelledby","avDateHeading");
    panel.innerHTML = `<form novalidate>
        <h3 id="avDateHeading"></h3>
        <div class="av-date-options">
            <label><input id="avDateOnly" type="checkbox">仅日期</label>
            <label><input id="avDateRange" type="checkbox">设置结束日期</label>
        </div>
        <label class="av-date-value">开始<input id="avDateStart" required autofocus></label>
        <label class="av-date-value">结束<input id="avDateEnd"></label>
        <small id="avDateZone"></small>
        <div id="avDateError" role="alert"></div>
        <div class="row">
            <button type="button" id="avDateClear">清空日期</button>
            <button type="button" id="avDateCancel">取消</button>
            <button type="submit" id="avDateApply">应用</button>
        </div>
    </form>`;
    const field = id => panel.querySelector("#avDate" + id);
    const start = field("Start"), end = field("End"), only = field("Only"), range = field("Range");
    const error = field("Error");
    field("Heading").textContent = column.name || "日期";
    field("Zone").textContent = "本地时区 · " + (Intl.DateTimeFormat().resolvedOptions().timeZone || "系统默认");
    only.checked = date.date_only;
    range.checked = date.end != null;
    const memory = new Map([[start,date.start],[end,date.end]]);
    function configure() {
        for (const box of [start,end]) {
            box.type = only.checked ? "date" : "datetime-local";
            box.value = local(memory.get(box),only.checked);
        }
        end.parentElement.hidden = end.disabled = !range.checked;
        error.textContent = "";
    }
    configure();
    only.onchange = () => {
        const next = new Map();
        try {
            for (const box of [start,end]) {
                next.set(box, box.value ? stamp(box.value,!only.checked,memory.get(box)) : null);
            }
        } catch (e) {
            only.checked = !only.checked;
            error.textContent = e.message;
            return;
        }
        for (const [box,ms] of next) memory.set(box,ms);
        configure();
    };
    range.onchange = () => {
        end.parentElement.hidden = end.disabled = !range.checked;
        if (range.checked && !end.value) {
            end.value = start.value;
            // A day-only start can still carry a hidden time of day.
            memory.set(end,memory.get(start));
        }
        error.textContent = "";
    };
    function close() { panel.close(); panel.remove(); }
    panel.onclose = () => panel.remove();
    field("Cancel").onclick = close;
    field("Clear").onclick = () => {
        apply({start:null,end:null,date_only:true});
        close();
    };
    panel.querySelector("form").onsubmit = event => {
        event.preventDefault();
        try {
            const first = stamp(start.value,only.checked,memory.get(start));
            const last = range.checked ? stamp(end.value,only.checked,memory.get(end)) : null;
            if (last != null && last < first) throw Error("结束时间不能早于开始时间。");
            apply({start:first,end:last,date_only:only.checked});
            close();
        } catch (e) {
            error.textContent = e.message;
        }
    };
    document.body.append(panel);
    panel.showModal();
}

export function dateEditor(column, cell, update) {
    const button = document.createElement("button");
    button.className = "av-date";
    button.type = "button";
    button.setAttribute("aria-haspopup","dialog");
    let current = cell.date;
    function render(label) {
        button.textContent = label || "设置日期";
        button.classList.toggle("empty",current.start == null);
        button.setAttribute("aria-label",(column.name || "日期") + " · " + button.textContent);
    }
    button.onclick = () => showEditor(column,current,next => {
        const original = cell.date;
        const changed = next.start !== original.start || next.end !== original.end ||
            (next.start != null && next.date_only !== original.date_only);
        current = changed ? next : original;
        const text = changed ? display(next,column.date_format) : cell.text;
        render(text);
        button.classList.toggle("modified",changed);
        update(current,text,changed);
    });
    render(cell.text);
    return button;
}
