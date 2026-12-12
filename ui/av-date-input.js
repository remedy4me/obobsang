// Keep the stored instant separately from the minute shown in the editor.
// An unchanged date can carry seconds, milliseconds, or a hidden time.
export function localDateInput(ms, dayOnly) {
    if (!Number.isSafeInteger(ms) || ms < -62135596800000 || ms > 253402300799999) return "";
    const d = new Date(ms);
    if (d.getFullYear() < 1 || d.getFullYear() > 9999) return "";
    const pad = n => String(n).padStart(2,"0");
    const day = [String(d.getFullYear()).padStart(4,"0"),pad(d.getMonth()+1),pad(d.getDate())].join("-");
    return dayOnly ? day : day + "T" + pad(d.getHours()) + ":" + pad(d.getMinutes());
}

export function dateInputMillis(raw, dayOnly, previous) {
    if (!raw) throw Error("请填写完整的日期和时间。");
    if (previous && localDateInput(previous,dayOnly) === raw) return previous;
    // ISO date-only strings use UTC in JavaScript. Supply local clock fields
    // explicitly and round-trip to catch normalized dates and DST gaps.
    const ms = new Date(dayOnly ? raw + "T00:00" : raw).getTime();
    if (!Number.isSafeInteger(ms) || !/^\d{4}-/.test(raw) || raw.startsWith("0000") ||
        localDateInput(ms,dayOnly) !== raw || (dayOnly && !localDateInput(ms,false).endsWith("T00:00"))) {
        throw Error("日期或本地时间无效。请检查日期和夏令时切换时间。");
    }
    if (ms === 0) throw Error("原版把这个时间点当作空值，请选择其他时间。");
    return ms;
}
