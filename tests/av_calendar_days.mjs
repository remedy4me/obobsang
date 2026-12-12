import test from "node:test";
import assert from "node:assert/strict";
import {dayKey,grid,shiftDate,bucket,plusDays} from "../ui/av-calendar-days.js";
process.env.TZ = "America/New_York";
const ms = s=>+new Date("2026-"+s);
const date = (a,b,day=false)=>({start:ms(a),end:b?ms(b):null,date_only:day});

test("month and week grids use natural days across both DST boundaries",()=>{
    const march=grid(ms("03-08T12:00"),0,false);
    assert.equal(march.length,35);
    assert.equal(dayKey(march[0]),"2026-03-01");
    assert.equal(march[8]-march[7],23*3600000);
    const fall=grid(ms("11-01T12:00"),0,true);
    assert.equal(fall[1]-fall[0],25*3600000);
    assert.equal(dayKey(grid(ms("01-01T10:00"),1,false)[0]),"2025-12-29");
    assert.equal(dayKey(grid(ms("01-01T10:00"),6,true)[0]),"2025-12-27");
});
test("calendar buckets match the native half-open endpoint rule",()=>{
    const days=grid(ms("03-07T12:00"),6,true);
    const nodes=[date("03-07T13:00","03-08T13:00",true),date("03-07T23:30","03-08T00:00"),
        date("03-08T00:00"),date("03-06T00:00","03-07T00:00"),null,
        date("02-01T18:00","03-09T00:00"),date("03-14T00:00")].map((date,id)=>({id,item:{date}}));
    const {buckets,undated}=bucket(days,nodes);
    assert.deepEqual(buckets.map(list=>list.map(n=>n.id)),[[0,1,5],[0,2,5],[],[],[],[],[]]);
    assert.deepEqual(undated,[nodes[4]]);
});
test("drag uses day deltas for both endpoints and preserves seconds and milliseconds",()=>{
    const d=date("03-07T09:14:39.530","03-08T12:30:44.123");
    assert.deepEqual(shiftDate(d,d.end,plusDays(d.end,1)),date("03-08T09:14:39.530","03-09T12:30:44.123"));
    const gap=date("03-07T02:30");
    assert.throws(()=>shiftDate(gap,gap.start,ms("03-08T12:00")),/本地时间/);
    assert.deepEqual(shiftDate({start:null},null,d.start),date("03-07T00:00",null,true));
});
test("a skipped midnight does not turn all-day cards into two-day events",()=>{
    const previous = process.env.TZ;
    try {
        process.env.TZ = "America/Santiago";
        const days = grid(ms("09-06T12:00"),0,true);
        assert.equal(new Date(days[0]).getHours(),1);
        assert.equal(new Date(days[1]).getHours(),0);
        const {buckets} = bucket(days,[{item:{date:date("09-06T12:00",null,true)}}]);
        assert.deepEqual(buckets.map(b=>b.length),[1,0,0,0,0,0,0]);
    } finally {
        process.env.TZ = previous;
    }
});
