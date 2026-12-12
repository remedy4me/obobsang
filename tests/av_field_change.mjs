import test from "node:test";
import assert from "node:assert/strict";
import {fieldRequest,reviewField} from "../ui/av-field-change.js";

const field={name:"<priority>",id:"tags",kind:"select",options:[{name:"<old>"},{name:"new"},{name:"other"}]};
const plan={token:[1,2],rows:5,cells:3,duplicates:2,options:1,impacts:["<peer>"],blockers:[]};
const submit=()=>document.getElementById("form").onsubmit({preventDefault(){}});
const kinds=new Map([["text","文本"],["select","单选"],["mSelect","多选"]]);
function dom(t){
    const nodes=new Map();
    class Node {
        constructor(tag,id){
            Object.assign(this,{tag,value:"",children:[],textContent:"",parentElement:{},classList:{toggle(){}}});
            if(id)nodes.set(id,this);
        }
        append(...kids){this.children.push(...kids);}
        replaceChildren(){this.children=[];}
        add(option){if(!this.children.length)this.value=option.value;this.append(option);}
        setAttribute(){}
        querySelector(key){return nodes.get(key);}
        set innerHTML(html){
            assert.equal(this.tag,"dialog");
            new Node("form","form");
            for(const m of html.matchAll(/<(\w+) [^>]*?id="([^"]+)"/g))new Node(m[1],m[2]);
            nodes.set(this.id,this);
        }
        showModal(){this.open=true;}
        close(){this.open=false;this.onclose();}
        remove(){nodes.delete(this.id);}
    }
    globalThis.Option=class {constructor(text,value){this.text=text;this.value=value;}};
    globalThis.document={createElement:tag=>new Node(tag),body:new Node("body"),getElementById:id=>nodes.get(id)};
    t.after(()=>{delete globalThis.document;delete globalThis.Option;});
    return key=>nodes.get("fieldReview"+key);
}

test("request uses immutable field ID and exact names",()=>{
    assert.deepEqual(fieldRequest(field,undefined),{kind:"delete",field:"tags"});
    assert.deepEqual(fieldRequest(field,"<old>","new",true),{kind:"merge",field:"tags",old:"<old>",into:"new",remove_old:true});
    assert.deepEqual(fieldRequest(field,undefined,"mSelect",false,kinds),{kind:"convert",field:"tags",into:"mSelect"});
    for(const into of ["<old>"," new ","missing"])assert.throws(()=>fieldRequest(field,"<old>",into,false));
    assert.throws(()=>fieldRequest(field,undefined,"relation",false,kinds));
});

test("merge preview never commits after inputs change, errors require fresh review",async t=>{
    const el=dom(t),applied=[];
    let complete=0;
    reviewField(field,"<old>",async()=>plan,async(request,token)=>{
        applied.push({request,token});
        if(applied.length===1)throw Error("stale peer");
    },()=>complete++);
    assert.equal(el("Name").textContent,"<priority> · <old>");
    assert.deepEqual(el("Target").children.map(o=>o.value),["new","other"]);
    await submit();
    assert.equal(el("Details").children.at(-1).textContent,"<peer>");
    el("Check").checked=true;
    el("Check").onchange();
    el("Remove").checked=true;
    el("Remove").onchange();
    await el("Apply").onclick();
    assert.equal(applied.length,0);
    assert.equal(el("Check").checked,false);
    el("Target").value="other";
    el("Target").onchange();
    for(let n=0;n<2;n++){
        await submit();
        assert.equal(el("Apply").disabled,true);
        el("Check").checked=true;
        el("Check").onchange();
        const save=el("Apply");
        await Promise.all([save.onclick(),save.onclick()]);
        if(!n) {
            assert.match(el("Error").textContent,/stale peer/);
            assert.equal(el("Check").checked,false);
            assert.equal(save.hidden,true);
        }
    }
    assert.equal(complete,1);
    assert.equal(applied.length,2);
    assert.equal(applied[1].request.into,"other");
    assert.equal(applied[1].request.remove_old,true);
    assert.deepEqual(applied[1].token,[1,2]);
    assert.equal(el(""),undefined);
});

test("blockers suppress confirmation even if an input is toggled programmatically",async t=>{
    const el=dom(t);
    let saved=false;
    reviewField(field,undefined,async()=>({...plan,blockers:["公式依赖"]}),async()=>saved=true,()=>{});
    await submit();
    assert.equal(el("Details").children.at(-1).textContent,"公式依赖");
    assert.equal(el("Apply").hidden,true);
    el("Check").checked=true;
    el("Check").onchange();
    await el("Apply").onclick();
    assert.equal(saved,false);
    el("Cancel").onclick();
    assert.equal(el(""),undefined);
});
test("select conversion suggests the other selection type, stale preview not reused",async t=>{
    const el=dom(t);
    reviewField(field,undefined,async()=>plan,async()=>{},()=>{},kinds);
    assert.equal(el("Target").value,"mSelect");
    await submit();
    assert.equal(el("Details").hidden,false);
    el("Target").value="text";
    el("Target").onchange();
    assert.equal(el("Details").hidden,true);
    assert.equal(el("Apply").hidden,true);
});
