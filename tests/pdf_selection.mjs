// Standalone tests of the same UI geometry and payload helpers used by WebKit.
import assert from "node:assert/strict";
import {readFile} from "node:fs/promises";
const source=await readFile(new URL("../ui/pdf-selection.js",import.meta.url));
const {capture,regions,lines,patch,removalMessage}=await import("data:text/javascript;base64,"+source.toString("base64"));
const rect=[.1,.2,.5,.3];
function frame(page,words) {
    const data={page,image:{words:words.map(text=>({text,rect}))}};
    const nodes=words.map(text=>({length:text.length}));
    const layer={children:nodes.map(firstChild=>({firstChild:{firstChild}})),contains:n=>nodes.includes(n)};
    const sheet={getBoundingClientRect:()=>({left:10,top:page===1?0:220,width:100,height:page===1?200:100})};
    return {layer,nodes,data,sheet};
}
const upper=frame(1,["Rust","inter-"]), lower=frame(2,["national","book"]);
const frames=[upper,lower];
const range={startContainer:upper.nodes[1],endContainer:lower.nodes[0],startOffset:0,endOffset:8,
    intersectsNode:n=>n===upper.nodes[1]||n===lower.nodes[0]};
const selection={rangeCount:1,getRangeAt:()=>range};
assert.deepEqual(capture(frames,selection),{area:false,text:"international",
    pages:[{page:1,rects:[rect]},{page:2,rects:[rect]}]});
range.endOffset=0;
assert.equal(capture(frames,selection).pages.length,1);
range.endContainer={};
assert.equal(capture(frames,selection),undefined);
const large=frame(1,Array(513).fill("x"));
Object.assign(range,{startContainer:large.nodes[0],endContainer:large.nodes.at(-1),endOffset:1,intersectsNode:()=>true});
assert.throws(()=>capture([large],selection),/512/);
assert.deepEqual(regions(frames,[100,270],[30,160]),[
    {page:1,rects:[[.2,.8,.9,1]]},{page:2,rects:[[.2,0,.9,.5]]}]);
assert.deepEqual(regions(frames,[20,201],[90,219]),[]);
const boxes=[[.1,.1,.2,.2],[.21,.1,.3,.2],[.4,.1,.6,.2]];
assert.deepEqual(lines(boxes,0,100,100),[[.1,.1,.3,.2],boxes[2]]);
assert.deepEqual(lines(boxes,90,100,100),boxes);
assert.deepEqual(lines([[.1,.1,.2,.2],[.1,.21,.2,.3]],90,100,100),[[.1,.1,.2,.3]]);
assert.deepEqual(boxes[0],[.1,.1,.2,.2]);
const entry={editable:true,color:2,border:false,content:"A\r\nB"};
assert.equal(patch(entry,"A\nB","A\nB",2,false),undefined);
assert.deepEqual(patch(entry,"A\nB","A\nB",3,true),{border:true,color:3});
assert.deepEqual(patch(entry,"A\nB","<x>",2,false),{text:"<x>"});
assert.equal(patch({...entry,fixed_label:true},"A","B",2,false),undefined);
assert.equal(patch({...entry,editable:false},"A","B",4,true),undefined);
const warning=removalMessage({blocks:2,archived:4,related:1,hidden:true});
assert.match(warning,/2 个引用块/);
assert.match(warning,/4 条相关记录/);
assert.match(warning,/手动关联/);
assert.match(warning,/未检查/);
console.log("Passed cross-page text, area, rotation, patch and deletion notices");
