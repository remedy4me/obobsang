import test from "node:test";
import assert from "node:assert/strict";
import {anchor,rowFeedback} from "../ui/av-rows.js";

test("manual drag resolves a visible anchor after removing the source",()=>{
    const ids=["a","b","c","d"];
    assert.equal(anchor(ids,"d","a",false),"");
    assert.equal(anchor(ids,"d","a",true),"a");
    assert.equal(anchor(ids,"a","d",true),"d");
    assert.equal(anchor(ids,"a","d",false),"c");
    assert.equal(anchor(ids,"a","b",true),"b");
    assert.deepEqual(ids,["a","b","c","d"]);
});

test("drag ignores a filtered item, drop onto itself, and a no-op",()=>{
    const ids=["a","b","c"];
    assert.equal(anchor(ids,"a","c",false),"b");
    for(const [a,b,after] of [["x","c",false],["a","hidden",true],["a","a",true],["a","b",false],["c","b",true]])
        assert.equal(anchor(ids,a,b,after),null);
});

test("feedback counts filtered-out row IDs once and never reports an unapplied filter as a match",()=>{
    const visible={rows:[{id:"a"},{id:"b"}]};
    assert.equal(rowFeedback(visible,["a","a"],"成功"),"成功。");
    assert.match(rowFeedback(visible,["c","c","a"],"保存"),/1 行.+已隐藏/);
    assert.match(rowFeedback(visible,["c","d","c"],"保存"),/2 行.+已隐藏/);
    assert.match(rowFeedback({...visible,filter_error:"invalid"},["c"],"成功"),/无法应用/);
});
