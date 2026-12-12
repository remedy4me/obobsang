// Exercise the real dialog state machine without a browser or third-party scripts.
import assert from "node:assert/strict";
import fs from "node:fs";
const src=fs.readFileSync(new URL("../ui/editor-command.js",import.meta.url));
const {editorCommand}=await import("data:text/javascript;base64,"+src.toString("base64"));

const elements=new Map();
class Node {
    children=[];style={};dataset={};value="";
    constructor(tag){this.tag=tag;}
    set innerHTML(html){
        assert.equal(this.tag,"dialog");
        for(const [,tag,id] of html.matchAll(/<(\w+) id="(\w+)"/g))elements.set(id,new Node(tag));
    }
    setAttribute(name,value){this[name]=value;}
    showModal(){this.open=true;}
    append(...items){this.children.push(...items);}
    add(option){if(!this.children.length)this.value=option.value;this.append(option);}
    replaceChildren(){this.children=[];this.value="";}
    remove(){elements.clear();}
    querySelector(s){return s==="pre"?(this.pre??=new Node("pre")):elements.get(s.slice(1));}
    close(){this.open=false;this.onclose();}
    click(){if(!this.disabled)this.onclick?.({detail:1});}
}
globalThis.Option=class {constructor(label,value){this.label=label;this.value=value;}};
globalThis.document={
    body:new Node("body"),
    createElement:tag=>new Node(tag),
    getElementById:id=>elements.get(id)
};
const $=suffix=>elements.get("editorCommand"+suffix);
const wait=()=>new Promise(resolve=>setImmediate(resolve));
const hostile='<img src=x onerror=alert(1)>';
const selection={id:1,revision:2,start:0,end:3,path:[0,0],text:"abc"};
const block={kind:"click-blockicon",id:"20261001000000-abcdefg",block_type:"NodeParagraph"};
const cancelled=[];
let opens=0,clicks=0,applies=0;
let enabled=false;
async function api(key,args){
    switch(key){
        case "plugins":return [{enabled,name:"sample",title:hostile,storage:{token:"v1"}}];
        case "cancel_editor_command":cancelled.push(args.receipt);return;
        case "open_editor_menu":{
            assert.deepEqual(args,{name:"sample",token:"v1",selection,scope:opens===0?{kind:"open-menu-content"}:block});
            return {menu:[{role:"item",text:hostile,enabled:false,depth:0},
                {role:"item",text:hostile,enabled:true,depth:1}],
                messages:[hostile],receipt:"menu"+(++opens)};
        }
        case "preview_editor_menu":{
            assert.deepEqual(args,{receipt:"menu"+opens,index:1});
            return {replacement:hostile,receipt:"write"+(++clicks),messages:[]};
        }
        case "apply_editor_command":
            applies++;
            assert.deepEqual(args,{receipt:"write2",id:1});
            return 3;
        default:throw Error(key);
    }
}
let result=editorCommand(api,selection);
await wait();
assert($("MenuBlock").hidden && $("MenuContent").disabled);
$("Cancel").click();
assert.equal(await result,undefined);
enabled=true;
result=editorCommand(api,selection,block);
await wait();
assert.equal(opens,0);
assert($("MenuBlockScope").textContent.includes(block.id));
$("MenuContent").click();
$("MenuContent").click();
await wait();
const [disabled,old]=$("MenuList").children;
assert.equal(opens,1);
assert.equal(disabled.textContent,hostile);
assert.equal($("Messages").querySelector("pre").textContent,hostile);
assert(disabled.disabled && $("Apply").hidden);
disabled.click();
$("MenuBlock").click();
await wait();
old.click();
assert.equal(clicks,0);
assert.deepEqual(cancelled,["menu1"]);
const active=$("MenuList").children[1];
active.click();
active.click();
await wait();
assert.equal(clicks,1);
assert.equal(applies,0);
assert.equal($("After").textContent,hostile);
assert.equal($("Apply").hidden,false);
$("Cancel").click();
assert.equal(await result,undefined);
assert.deepEqual(cancelled,["menu1","write1"]);
result=editorCommand(api,selection,block);
await wait();
$("MenuBlock").click();
await wait();
$("MenuList").children[1].click();
await wait();
$("Apply").click();
$("Apply").click();
assert.deepEqual(await result,{revision:3,end:hostile.length});
assert.equal(applies,1);
console.log("Plugin menu scope, inert labels, stale items, cancellation and explicit application passed.");
