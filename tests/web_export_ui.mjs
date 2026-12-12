import assert from "node:assert/strict";
import {selection} from "../ui/web-export.js";

const plan = {
    token:"checked", tree:true, pages:[], domains:["example.org"],
    images:[{bytes:1234,count:2},{bytes:2_000_000,count:13}]
};
assert.deepEqual(selection(plan,[],false,true),
    {token:"checked",tree:true,images:[],links:false,toc:true});
assert.deepEqual(selection(plan,[0,0],true,false),
    {token:"checked",tree:true,images:[0],links:true,toc:false});
assert.equal(selection({...plan,domains:[]},[],true,true).links,false);
for (const input of [[-1],[2],[1],["0"],[NaN]]) {
    assert.throws(()=>selection(plan,input,false,false));
}
console.log("HTML selection and repeated image limits verified.");
