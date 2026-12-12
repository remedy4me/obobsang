import test from "node:test";
import assert from "node:assert/strict";
import {fieldAction,validDraft,storedCell,formulaControls} from "../ui/av-formula.js";

function dom(t) {
    const nodes = new Map();
    class Node {
        constructor(tag,id) {
            Object.assign(this,{tag,value:"",children:[],textContent:"",parentElement:{}});
            if (id) nodes.set(id,this);
        }
        append(...kids){this.children.push(...kids);}
        replaceChildren(){this.children=[];}
        get length(){return this.children.length;}
        add(option){if(!this.length)this.value=option.value;this.append(option);}
        setAttribute(){}
        querySelector(id){return nodes.get(id);}
        set innerHTML(html){
            assert.equal(this.tag,"dialog");
            new Node("form","form");
            for(const m of html.matchAll(/<(\w+) id="([^"]+)"/g))new Node(m[1],m[2]);
            nodes.set(this.id,this);
        }
        showModal(){this.open=true;}
        close(){this.open=false;this.onclose();}
        remove(){nodes.delete(this.id);}
        focus(){}
        setRangeText(value){this.value+=value;}
    }
    globalThis.Option=class {constructor(text,value){this.text=text;this.value=value;}};
    globalThis.document={createElement:tag=>new Node(tag),body:new Node("body"),getElementById:id=>nodes.get(id)};
    globalThis.confirm=()=>false;
    t.after(()=>{delete globalThis.document;delete globalThis.Option;delete globalThis.confirm;});
    new Node("button","tableFormulaOpen");
    new Node("small","tableFormulaNotice");
    return id=>nodes.get(id);
}

test("static ID references are quoted, UTF-8 limit matches Rust, clearing is explicit",()=>{
    const id='price"\n.action{env}';
    assert.equal(fieldAction({id}),".action{index .id_mod "+JSON.stringify(id)+"}");
    assert.ok(validDraft(""," ","hello"));
    assert.ok(validDraft("","a"," "));
    assert.equal(validDraft("price","",""),"");
    assert.equal(validDraft("price","","😀".repeat(8192)),"");
    assert.ok(validDraft("price","","😀".repeat(8193)));
    assert.ok(validDraft("price","","\0"));
});
test("display templates cannot overwrite raw input or inject markup",t=>{
    dom(t);
    const host=document.createElement("td");
    const value={text:"<img src=x onerror=bad()>",stored:"12",editable:true};
    const cell=storedCell(value,host);
    assert.equal(cell.text,"12");
    assert.equal(cell.editable,true);
    assert.equal(host.children[0].textContent,value.text);
    const raw={text:"12"};
    assert.equal(storedCell(raw,host),raw);
    assert.equal(host.children.length,1);
});
test("draft protection, read-only preview, failed commit and retry",async t=>{
    const get=dom(t), attempts=[];
    let ready=false;
    const panel=()=>get("avFormulaDialog");
    const table={fields:[{id:"p",kind:"block",name:"项目"},{id:"t",kind:"template",name:"标签"}],
        formulas:[{id:"t",source:".action{.项目}",error:"请输入其他内容"}]};
    formulaControls(table,()=>ready,async edit=>{
        attempts.push(["preview",edit]);return {total:9,samples:[["<b>","<script>"]]};},
        async edit=>{attempts.push(["save",edit]);if(attempts.length===2)throw Error("版本过期");});
    const open=get("tableFormulaOpen");
    open.onclick();
    assert.equal(panel(),undefined);
    ready=true;
    open.onclick();
    const name=get("avFormulaName"),source=get("avFormulaSource"),field=get("avFormulaField");
    assert.ok(panel().open);
    name.value=" 合计 ";
    get("avFormulaInsert").onclick();
    assert.equal(source.value,fieldAction({id:"p"}));
    field.value="t";field.onchange();
    get("avFormulaCancel").onclick();
    assert.equal(field.value,"");
    assert.ok(panel().open);
    await get("avFormulaPreview").onclick();
    assert.deepEqual(attempts,[["preview",{field:null,name:"合计",source:source.value}]]);
    assert.deepEqual(get("avFormulaResults").children[1].children.map(c=>c.textContent),["<b>","<script>"]);
    const submit=()=>get("form").onsubmit({preventDefault(){}});
    submit();submit();
    await new Promise(resolve=>setImmediate(resolve));
    assert.equal(attempts.length,2);
    assert.match(get("avFormulaError").textContent,/版本过期/);
    assert.ok(panel().open);
    globalThis.confirm=()=>true;
    field.value="t";field.onchange();
    assert.equal(source.value,table.formulas[0].source);
    assert.ok(get("avFormulaSave").disabled);
    source.value="新";source.oninput();submit();
    await new Promise(resolve=>setImmediate(resolve));
    assert.equal(panel(),undefined);
    assert.deepEqual(attempts[2],["save",{field:"t",name:"",source:"新"}]);
});
