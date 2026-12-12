import test from "node:test";
import assert from "node:assert/strict";
import {dateInputMillis as stamp, localDateInput as local} from "../ui/av-date-input.js";
import {dateSupported} from "../ui/av-filter-date.js";

test("new dates use the local calendar and validate leap years", () => {
    for (const day of ["0099-01-01","2024-02-29","2000-01-01","2025-12-31"]) {
        const ms = stamp(day,true);
        assert.equal(local(ms,false),day + "T00:00");
        assert.equal(new Date(ms).getHours(),0);
    }
    for (const invalid of ["","2023-02-29","2000-13-12","0000-01-01","2024-04-31"])
        assert.throws(() => stamp(invalid,true));
    assert.throws(() => stamp(local(0,false),false));
});

test("unchanged date or minute keeps hidden milliseconds", () => {
    const start = new Date(2024,1,29,11,42,38,927).getTime();
    assert.equal(stamp("2024-02-29",true,start),start);
    assert.equal(stamp("2024-02-29T11:42",false,start),start);
    assert.equal(stamp("2024-02-29T11:43",false,start),new Date(2024,1,29,11,43).getTime());
    assert.equal(local(null,true),"");
});

test("DST gaps are invalid and existing instants in a repeated hour keep their offset", () => {
    const wallTime = "2026-03-08T02:15";
    if (new Date(wallTime).getHours() !== 2) assert.throws(() => stamp(wallTime,false));
    else assert.equal(local(stamp(wallTime,false),false),wallTime);
    if (Intl.DateTimeFormat().resolvedOptions().timeZone !== "America/New_York") return;
    for (const offset of ["-04:00","-05:00"]) {
        const ms = Date.parse("2026-11-01T01:20:48.210"+offset);
        assert.equal(stamp("2026-11-01T01:20",false,ms),ms);
    }
});

test("Go empty relative operands are editable while extensions are preserved read-only", () => {
    const only = (o,keys) => o && Object.keys(o).every(k => keys.includes(k));
    const leaf = {operator:"=",column:"test",dateEndpoint:"end",
        relativeDate:{count:1,unit:3,direction:-1},
        value:{type:"date",date:{content:0,content2:0,hasEndDate:false,isNotEmpty:false,
            isNotEmpty2:false,isNotTime:true,formattedContent:""}}};
    assert.ok(dateSupported(leaf,only));
    leaf.value.date.extra = 1;
    assert.ok(!dateSupported(leaf,only));
});
