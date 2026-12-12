// Local civil days. Midnight-to-midnight can be 23 or 25 hours. Keep
// timestamps as stored until a user explicitly moves or edits an event.
import {dateInputMillis,localDateInput} from "./av-date-input.js";

export const dayKey = ms => localDateInput(ms,true);
export function dayStart(ms) {
    const d = new Date(ms);
    d.setHours(0,0,0,0);
    return +d;
}
export function plusDays(ms, days) {
    const d = new Date(ms);
    d.setDate(d.getDate()+days);
    return +d;
}
export function month(ms, delta) {
    const d = new Date(ms);
    d.setDate(1);
    d.setMonth(d.getMonth()+delta);
    return dayStart(+d);
}
function ordinal(ms) {
    const d = new Date(ms);
    return Date.UTC(d.getFullYear()+400,d.getMonth(),d.getDate()) / 86400000;
}
export function grid(anchor, start, weekly) {
    const first = weekly ? dayStart(anchor) : month(anchor,0);
    const base = plusDays(first,-((new Date(first).getDay()-start+7)%7));
    const span = weekly ? 7 : Math.ceil((ordinal(month(first,1))-ordinal(base))/7)*7;
    return Array.from({length:span},(_,i)=>dayStart(plusDays(base,i)));
}

export function shiftDate(date, origin, target) {
    if (date.start==null) {
        return {start:dateInputMillis(dayKey(target),true),end:null,date_only:true};
    }
    const days = ordinal(target)-ordinal(origin);
    function shift(ms) {
        if (ms==null || !days) return ms;
        const next = plusDays(ms,days);
        if (!next || !dayKey(next) || ordinal(next)-ordinal(ms)!==days ||
            localDateInput(ms,false).slice(11)!==localDateInput(next,false).slice(11)) {
            throw Error("目标日期的本地时间不存在，请打开卡片设置时间。");
        }
        return next;
    }
    const start = shift(date.start), end = shift(date.end);
    if (end!=null && end<start) throw Error("移动后结束时间早于开始时间。");
    return {start,end,date_only:date.date_only};
}

// Half-open intervals: a timed end at 00:00 is not a second event on the
// following day. A day-only range includes the entire end day.
export function bucket(days, nodes) {
    const buckets = days.map(()=>[]), undated = [];
    const lo=days[0], hi=dayStart(plusDays(days.at(-1),1));
    for (const node of nodes) {
        const date = node.item.date;
        if (date?.start==null) { undated.push(node); continue; }
        const start=date.date_only ? dayStart(date.start) : date.start;
        const end=date.date_only ? dayStart(plusDays(dayStart(date.end ?? date.start),1)) : date.end ?? start;
        if (start>=hi || (end<=lo && start<lo)) continue;
        const first=Math.max(0,ordinal(start)-ordinal(lo));
        for (let i=first;i<days.length && (i===first || days[i]<end);i++) buckets[i].push(node);
    }
    return {buckets,undated};
}
