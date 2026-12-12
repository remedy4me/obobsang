import test from "node:test";
import assert from "node:assert/strict";
import {readingPosition,restartController,restoreReading} from "../ui/reopen.js";

const note={book:2,id:7,revision:3,trash:false,title:"secret",body:"secret",path:"/tmp/never-here"};
const expected={book:2,tree:true,note:7,owner:2,revision:3,top:310};
function capture(top=310) { return readingPosition({book:2,tree:true,note,trash:false,top}); }
test("metadata excludes text and filters, never persists trash or an unrelated note",()=>{
    assert.deepEqual(capture(),expected);
    assert.equal(capture(-1).top,0);
    assert.equal(capture(Infinity).top,0);
    assert.equal(capture(400000000).top,100000000);
    assert.equal(readingPosition({book:2,note,trash:true}),null);
    assert.equal(readingPosition({book:2,note:{...note,trash:true}}),null);
    assert.deepEqual(readingPosition({book:4,tree:true,note,top:200}),
        {book:4,tree:true,note:null,owner:null,revision:null,top:0});
    assert.deepEqual(readingPosition({book:null,tree:true,note,top:200}),{...expected,book:null,tree:false,top:200});
});
test("skip explicit file, import offer, or link until subsequent navigation",async()=>{
    for (const [pending,offer] of [[true,null],[false,"/tmp/ignored"]]) {
        const writes=[];
        const app=restartController(async(op,args)=>{
            if (op==="reopen_session") return {session:{lease:"x",position:expected},pending};
            writes.push([op,args]);
        },capture,assert.fail);
        assert.equal(await app.start(offer),null);
        app.touch();
        app.ready();
        await app.flush();
        assert.deepEqual(writes,[]);
        app.touch();
        await app.flush();
        assert.deepEqual(writes,[["save_position",{lease:"x",position:expected}]]);
    }
});
test("changing preferences drains in-flight writes, disabling cancels pending scroll",async()=>{
    let release,top=0;
    const calls=[];
    const api=async(op,args)=>{
        if (op==="reopen_session") return {session:{lease:"a",position:expected}};
        calls.push([op,args]);
        if (op==="save_position") return new Promise(resolve=>release=resolve);
        return {lease:null};
    };
    const app=restartController(api,()=>capture(top),assert.fail);
    assert.deepEqual(await app.start(),expected);
    app.ready();
    top=10;app.touch();
    top=20;app.touch();
    const work=app.flush();
    await Promise.resolve();
    assert.deepEqual(calls,[["save_position",{lease:"a",position:capture(20)}]]);
    top=50;app.touch();
    const save=app.configure("v",false,false);
    assert.equal(calls.length,1);
    release();
    await work;
    await save;
    app.touch();await app.flush();
    assert.deepEqual(calls[1],["set_reopen",{version:"v",enabled:false,remember:false,position:null}]);
    assert.equal(calls.length,2);
});
test("stale session errors do not block a normal close or retry old positions",async()=>{
    let writes=0,errors=0;
    const app=restartController(async op=>{
        if (op==="reopen_session") return {session:{lease:"stale"}};
        writes++;throw Error("stale");
    },capture,()=>errors++);
    await app.start();
    app.ready();
    await app.flush();
    app.touch();await app.flush();
    assert.equal(writes,1);assert.equal(errors,1);
});
test("restore checks fresh note owner, trash and revision before applying scroll",async()=>{
    const steps=[];
    const run=async(current,books=[{id:2}])=>{
        steps.length=0;
        await restoreReading(expected,{
            books,
            select:(id,tree)=>steps.push(["select",id,tree]),
            get:async()=>current,
            show:id=>steps.push(["show",id]),
            refresh:reset=>steps.push(["refresh",reset]),
            scroll:top=>steps.push(["scroll",top]),
            notify:()=>steps.push(["unavailable"])
        });
        return [...steps];
    };
    const good=[["select",2,true],["show",7],["refresh",false]];
    assert.deepEqual(await run(note),[...good,["scroll",310]]);
    assert.deepEqual(await run({...note,revision:4}),good);
    for (const stale of [{...note,book:3},{...note,trash:true},null])
        assert.deepEqual(await run(stale),[["select",2,true],["unavailable"],["refresh",true]]);
    assert.deepEqual(await run(note,[]),[["refresh",true]]);
});
