// No WebView required. The live Tauri workflow is in card_round_desktop.py.
import assert from "node:assert/strict";
import {readFile} from "node:fs/promises";
const source = await readFile(new URL("../ui/card-rounds.js", import.meta.url));
const {openRounds} = await import("data:text/javascript;base64," + source.toString("base64"));

class Element {
    children = [];
    dataset = {};
    append(...children) {
        for (const c of children) if (typeof c === "object") c.parent = this;
        this.children.push(...children);
    }
    replaceChildren(...children) { this.children = []; this.append(...children); }
    replaceWith(...items) {
        this.parent.children.splice(this.parent.children.indexOf(this),1,...items);
        for (const item of items) item.parent=this.parent;
    }
    setAttribute(name,value) { this[name]=value; }
    focus() {}
    showModal() { this.open=true; }
    close() { this.open=false; this.onclose(); }
    remove() { this.replaceWith(); }
    all() { return [this,...this.children.flatMap(c=>c.all?.() || [])]; }
    querySelectorAll(sel) {
        assert.equal(sel,"input:checked");
        return this.all().filter(el=>el.checked);
    }
    querySelector(sel) {
        if (sel==='[data-rating="good"]') return this.all().find(c=>c.dataset.rating==="good");
        return this.all().find(c=>c.id && sel.split(", ").includes("#"+c.id));
    }
}
const body = new Element();
globalThis.document={body,createElement:()=>new Element()};
const id = key=>body.all().find(c=>c.id===key);
const grade = key=>body.all().find(c=>c.dataset.rating===key);
const flush=()=>new Promise(resolve=>setImmediate(resolve));
const writes=[];
let failRead=false, early=true;
const api=async (op,args)=>{
    switch (op) {
    case "round_plan":
        return {books:{1:"One",2:"Two"},sets:[{id:"test",name:"<label>"}],active:[],token:"plan",count:1,new:1};
    case "start_round":
        assert.deepEqual(args.scope,{books:[1,2],sets:["test"],limit:20});
        assert.equal(args.token,"plan");
        return "session";
    case "study_round":
        if (failRead) { failRead=false; throw Error("read fault"); }
        return {finished:early?0:1,total:1,skipped:0,siblings:0,repeats:early?1:0,scores:[1,0,0,0],
            duration_ms:700,token:"ticket",next:early?{id:"card",title:"<title>",content:"<answer>",due:Date.now()+10000,early}:null};
    case "round_action":
        assert.equal(args.token,"ticket");
        writes.push(args.action);
        if (writes.length===1) throw Error("conflict");
        early=false;
        failRead=true;
        return null;
    default: throw Error("unexpected "+op);
    }
};
const closed=openRounds(api,1);
await flush();
for (const el of body.all().filter(c=>c.name)) el.checked=true;
id("roundStart").parent.onchange();
assert.ok(id("roundStart").disabled);
id("roundUpdate").onclick();
await flush();
id("roundStart").onclick();
await flush();
assert.ok(!id("roundAnswer") && !id("roundReveal"));
for(let i=0;i<2;i++){
    id("roundEarly").onclick();
    assert.ok(!id("roundAnswer"));
    id("roundReveal").onclick();
    assert.equal(id("roundAnswer").textContent,"<answer>");
    const click=grade("good").onclick;
    click();
    click();
    await flush();
    assert.equal(writes.length,i+1);
    assert.equal(writes[i].learn_ahead,true);
    assert.equal(writes[i].card,"card");
    assert.ok(id("roundStatus").textContent.includes(i===0?"conflict":"已保存"));
    id("roundRetry").onclick();
    await flush();
    assert.equal(writes.length,i+1);
}
assert.ok(id("roundFinish"));
id("roundClose").onclick();
await closed;
assert.ok(!id("studyRound"));
console.log("Verified scope preview, early study, conflicts, double-click and read-only recovery");
