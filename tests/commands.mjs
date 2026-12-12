import assert from "node:assert/strict";
import {test} from "node:test";
import {commands,normalize,rank,recents,paletteKey} from "../ui/command-model.js";

test("search normalizes mixed script, compound names, punctuation and spaces",()=>{
    assert.equal(normalize("  ＦｉｎｄIn_doc/path\\d:e-f  "),"find in doc path d e f");
    assert.equal(rank(commands,"搜索 正则")[0].id,"deepSearch");
    assert.equal(rank(commands,"每日 日志").length,0);
    assert.equal(rank(commands,"OpenInNewWindow")[0].id,"pop");
    assert.equal(rank(commands,"  EXPORT   .ＭＤ")[0].id,"export");
    assert.equal(rank(commands,"  双向关联没有命令  ").length,0);
});
test("history promotes only tied results, ignores unavailable commands and keeps order",()=>{
    const history=recents([1,""," ",null,"history","links","links","ghost"],"links");
    assert.deepEqual(history,["links","history","ghost"]);
    assert.equal(recents(Array.from({length:80},(_,i)=>String(i)),"1").length,64);
    assert.deepEqual(recents({0:"garbage"}),[]);
    assert.deepEqual(rank(commands,"",history).slice(0,3).map(c=>c.id),["links","history",commands[0].id]);
    assert.equal(rank(commands,"搜索笔记",["deepSearch"])[0].id,"search");
    assert.equal(rank(commands.filter(c=>c.id!=="new"),"",["new"]).some(c=>c.id==="new"),false);
    assert.equal(new Set(commands.map(c=>c.id)).size,commands.length);
    assert(!commands.some(c=>c.id==="remove"||c.id==="flatten"));
});
test("native shortcut guards composition, AltGr, repetition and consumed events",()=>{
    const k={key:"P",code:"KeyP",altKey:true,shiftKey:true};
    assert(paletteKey(k));
    assert(paletteKey({...k,key:"∏"}));
    for (const invalid of [{altKey:false},{shiftKey:false},{key:"Q",code:"KeyQ"},{ctrlKey:true},{metaKey:true},
        {keyCode:229},{isComposing:true},{repeat:true},{defaultPrevented:true}]) {
        assert(!paletteKey({...k,...invalid}));
    }
});
