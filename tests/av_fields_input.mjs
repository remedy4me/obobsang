// node --test tests/av_fields_input.mjs
import assert from "node:assert/strict";
import test from "node:test";
import {fieldControls} from "../ui/av-fields.js";

function controls(t, load, save) {
    let dialog;
    class Node {
        constructor(tag) {
            this.dataset = {};
            this.nodes = new Map();
            this.children = [];
            this.options = [];
            this.tag = tag;
            this.selectedIndex = -1;
            this.content = "";
        }
        set innerHTML(html) {
            for (const m of html.matchAll(/<(\w+) id="([^"]+)"/g)) {
                this.nodes.set("#" + m[2], new Node(m[1]));
            }
        }
        querySelector(key) {
            if (!this.nodes.has(key)) this.nodes.set(key,new Node("element"));
            return this.nodes.get(key);
        }
        append(node) {
            this.children = this.children.filter(n=>n!==node).concat(node);
        }
        setAttribute(k,v) {this[k]=v;}
        add(option) { this.options.push(option); if (this.selectedIndex < 0) this.selectedIndex = 0; }
        replaceChildren(...nodes) { this.options = nodes; this.selectedIndex = nodes.length ? 0 : -1; }
        get value() { return this.tag==="select" ? this.options[this.selectedIndex]?.value ?? "" : this.content; }
        set value(v) {
            if (this.tag==="select") this.selectedIndex=this.options.findIndex(o=>o.value===v);
            else this.content = v;
        }
        input(value) {this.value = value; this.oninput();}
        change(value) {this.value = value; return this.onchange();}
        click() {if (!this.disabled) return this.onclick({currentTarget:this});}
        focus() {}
        scrollIntoView() {}
        showModal() {this.open=true;}
        close() {this.open=false;this.onclose();}
        remove() {dialog = undefined;}
    }
    const open = new Node("button");
    globalThis.Option = class {constructor(label,value){this.label=label;this.value=value;}};
    globalThis.document = {body:{append(node){dialog=node;}},
        getElementById:id=>id==="tableFieldsOpen" ? open : dialog, createElement:tag=>new Node(tag)};
    t.after(()=>{delete globalThis.document;delete globalThis.Option;});
    const fields = [
        {id:"title",name:"主键",kind:"block",hidden:false},
        {id:"a",name:"目标一",kind:"relation",hidden:false},
        {id:"b",name:"目标二",kind:"relation",hidden:true},
    ];
    fieldControls({fields},()=>true,load,save);
    open.click();
    return {fields,open,dialog:()=>dialog,el:key=>dialog.querySelector("#avFields"+key)};
}

test("field layout drafts retain hidden IDs, avoid duplicates and survive a failed save", async t=>{
    const payloads=[];
    const {el,fields,dialog}=controls(t,null,async edit=>{
        payloads.push(edit);
        if(payloads.length===1) throw Error("conflict");
    });
    const row=el("Rows").children[2];
    row.querySelector(".av-field-up").click();
    row.querySelector('input[type="text"]').input("新名称");
    assert.equal(el("New").disabled,true);
    const visible=row.querySelector('input[type="checkbox"]');
    visible.checked=true;
    visible.onchange();
    const first=el("Save").click();
    el("Save").click();
    await first;
    assert.match(el("Error").textContent,/conflict/);
    assert.equal(fields[2].name,"目标二");
    assert.equal(payloads.length,1);
    assert.deepEqual(payloads[0],{action:"layout",fields:[
        {id:"title",name:"主键",hidden:false},{id:"b",name:"新名称",hidden:false},{id:"a",name:"目标一",hidden:false}]});
    await el("Save").click();
    assert.equal(dialog(),undefined);
});

test("late target responses cannot change the selected relation, revision, or blank operator",async t=>{
    const pending = {}, requests=[];
    const {el}=controls(t,id=>new Promise(resolve=>{pending[id]=resolve;}),async edit=>requests.push(edit));
    el("New").click();
    el("Name").input("作者");
    const first=el("Kind").change("rollup");
    const second=el("Relation").change("b");
    assert.equal(el("Save").disabled,true);
    pending.b([{id:"bb",revision:8,columns:[{id:"value",name:"价格",kind:"number",operators:["","Sum"]}]}]);
    await second;
    pending.a([{id:"aa",revision:2,columns:[]}]);
    await first;
    assert.equal(el("Save").disabled,false);
    await el("Save").click();
    assert.deepEqual(requests,[{action:"rollup",name:"作者",relation:"b",column:"value",operator:"",target_revision:8}]);
});

test("two-way links require an explicit back field name and use the selected target revision",async t=>{
    const requests=[];
    const {el}=controls(t,async()=>[{id:"a",revision:2},{id:"b",revision:9}],async edit=>requests.push(edit));
    el("New").click();
    el("Name").input("推荐人");
    await el("Kind").change("relation");
    el("Target").change("b");
    el("TwoWay").checked=true;
    el("TwoWay").onchange();
    assert.equal(el("Save").disabled,true);
    el("Back").input("推荐作品");
    await el("Save").click();
    assert.deepEqual(requests,[{action:"relation",name:"推荐人",target:"b",target_revision:9,back_name:"推荐作品"}]);
});
