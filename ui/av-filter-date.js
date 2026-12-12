import {localDateInput, dateInputMillis} from "./av-date-input.js";

const between = "Is between";
const empty = op => op === "Is empty" || op === "Is not empty";
const units = ["天","周","月","年"];
const current = ["今天","本周","本月","今年"];

const localDay = ms => localDateInput(ms,true);
const timestamp = (day,original) => dateInputMillis(day,true,original);

function relativeAllowed(part) {
    return part && [-1,0,1].includes(part.direction) && [0,1,2,3].includes(part.unit)
        && Number.isInteger(part.count) && part.count >= (part.direction ? 1 : 0) && part.count <= 999;
}

export function dateSupported(rule, only) {
    const {dateEndpoint,relativeDate,relativeDate2,operator,value} = rule;
    if (!only(rule,["column","operator","dateEndpoint","relativeDate","relativeDate2","value","valueSource"])
        || ![undefined,"","start","end"].includes(dateEndpoint)
        || !only(value,["type","date"]) || value.type !== "date") return false;
    const date = value.date;
    const blank = !date || (only(date,["isNotTime","content","isNotEmpty","hasEndDate","content2","isNotEmpty2","formattedContent"])
        && !date.isNotEmpty && !date.isNotEmpty2 && !date.hasEndDate && !date.content && !date.content2 && !date.formattedContent);
    if (empty(operator)) return blank && !relativeDate && !relativeDate2;
    if (relativeDate) {
        const valid = part => only(part,["unit","direction","count"]) && relativeAllowed(part);
        return blank && valid(relativeDate) && (operator === between ? valid(relativeDate2) : !relativeDate2);
    }
    const valid = ms => ms !== 0 && !!localDay(ms);
    return !relativeDate2 && only(date,["isNotTime","content","isNotEmpty","hasEndDate","content2","isNotEmpty2","formattedContent"])
        && !date.formattedContent && date.isNotTime === true && date.isNotEmpty === true && valid(date.content)
        && (operator === between ? date.hasEndDate === true && date.isNotEmpty2 === true && valid(date.content2)
            : !date.hasEndDate && !date.isNotEmpty2 && !date.content2);
}

export function describeDate(rule, op, unset) {
    const {value,operator,relativeDate,relativeDate2,dateEndpoint} = rule;
    if (empty(operator)) return op;
    const endpoint = dateEndpoint === "end" ? "结束日期（无结束时取开始）" : "开始日期";
    function relative(part) {
        if (!relativeAllowed(part)) return "无效相对日期";
        if (!part.direction) return current[part.unit];
        const span = part.count + units[part.unit];
        return part.direction < 0 ? "过去" + span : span + "后";
    }
    const date = value?.date;
    if (!relativeDate && (!date || (date.isNotEmpty && operator === between && (!date.content || !date.content2))))
        return endpoint + "（条件不完整，匹配非空日期）";
    if (!relativeDate && !date.isNotEmpty) return unset;
    const start = relativeDate ? relative(relativeDate) : localDay(date.content) || "无效日期";
    const end = relativeDate ? relative(relativeDate2 ?? relativeDate) : localDay(date.content2) || "未设置";
    if (operator === between && (relativeDate?.direction === 0 || relativeDate2?.direction === 0))
        return endpoint + " 位于 " + start + " 或 " + end;
    return endpoint + " " + op + " " + start + (operator === between ? " 至 " + end : "");
}

function control(tag, name, label) {
    const node = document.createElement(tag);
    node.className = "av-filter-" + name;
    node.setAttribute("aria-label",label);
    return node;
}

function relativeInput(side,label,initial) {
    const row = control("div","relative-" + side,label);
    const direction = control("select","direction",label + "方向");
    direction.append(new Option("过去","-1"),new Option("当前","0"),new Option("之后","1"));
    direction.value = String(initial?.direction ?? 0);
    const unit = control("select","unit",label + "单位");
    const count = control("input","count",label + "数量");
    count.type = "number";
    count.min = "1";
    count.max = "999";
    count.step = "1";
    count.value = String(initial?.count || 1);
    function update() {
        const now = direction.value === "0";
        count.hidden = now;
        const selected = unit.value || String(initial?.unit ?? 0);
        unit.replaceChildren(...(now ? current : units).map((name,i) => new Option(name,String(i))));
        unit.value = selected;
    }
    direction.onchange = update;
    update();
    row.append(direction,count,unit);
    return {row,read() {
        const part = {direction:Number(direction.value),unit:Number(unit.value),
            count:count.hidden ? (initial?.direction===0 ? initial.count : 1) : count.valueAsNumber};
        if (!relativeAllowed(part)) throw Error("相对日期数量须为 1 到 999 的整数。");
        return part;
    }};
}

export function dateEditor(host, initial) {
    const endpoint = control("select","endpoint","选择字段的比较端点");
    endpoint.append(new Option("开始日期","start"),new Option("结束日期（缺省取开始）","end"));
    endpoint.value = initial?.dateEndpoint || "start";
    const mode = control("select","date-mode","日期方式");
    mode.append(new Option("固定日期（本地）","absolute"),new Option("相对日期","relative"));
    mode.value = initial?.relativeDate ? "relative" : "absolute";
    const date = initial?.value?.date;
    function fixed(side,label,ms) {
        const input = control("input","date-" + side,label);
        input.type = "date";
        input.min = "0001-01-01";
        input.max = "9999-12-31";
        input.value = localDay(ms);
        return input;
    }
    const start = fixed("start","比较日期",date?.content);
    const originalEnd = date?.isNotEmpty2 ? date.content2 : undefined;
    const end = fixed("end","区间上界",originalEnd);
    const first = relativeInput("start","比较日期",initial?.relativeDate);
    const second = relativeInput("end","区间上界",initial?.relativeDate2);
    const to = control("small","date-to","至");
    let operator;
    function update(op) {
        operator = op;
        if (empty(op)) { host.replaceChildren(); return; }
        const relative = mode.value === "relative";
        host.replaceChildren(endpoint,mode,relative ? first.row : start);
        if (op === between) {
            to.textContent = relative ? "至（含「当前」时取两个时段的并集）" : "至";
            host.append(to,relative ? second.row : end);
        }
    }
    mode.onchange = () => { update(operator); mode.focus(); };
    return {update, read() {
        const result = {value:{type:"date"}};
        if (date && !date.isNotEmpty && !date.isNotEmpty2) result.value.date = date;
        if (empty(operator)) return result;
        result.dateEndpoint = endpoint.value;
        if (mode.value === "relative") {
            result.relativeDate = first.read();
            if (operator === between) result.relativeDate2 = second.read();
        } else {
            const range = operator === between;
            result.value.date = {
                content:timestamp(start.value,date?.content),isNotTime:true,isNotEmpty:true,
                content2:range ? timestamp(end.value,originalEnd) : 0,
                hasEndDate:range,isNotEmpty2:range,formattedContent:""
            };
        }
        return result;
    }};
}
