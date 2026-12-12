import test from "node:test";
import assert from "node:assert/strict";
import {orderedViews, actionFor, manageViews} from "../ui/av-manage.js";

const table={
    views:[{id:"tab",name:"a"}],galleries:[{id:"gal",name:"b"}],
    boards:[{id:"board",name:"c"}],calendars:[{id:"cal",name:"d"}],
    view_order:["board","tab","cal","gal"]
};
const views=orderedViews(table);
const plan={token:[1,2],rows:4,remaining:3,mirrors:7,next:"board",impacts:[{title:"<doc>",blocks:2}]};
const submit=()=>document.getElementById("form").onsubmit({preventDefault(){}});

test("native order crosses layouts and flat actions cannot self-anchor",()=>{
    assert.deepEqual(views.map(v=>v.type),["kanban","table","calendar","gallery"]);
    assert.deepEqual(actionFor(views[0],"move","",""),{kind:"move",after:null});
    assert.throws(()=>actionFor(views[0],"move","","board"));
    assert.throws(()=>actionFor(views[0],"rename"," c "));
    assert.throws(()=>actionFor(views[0],"bad","title"));
    assert.deepEqual(actionFor(views[0],"duplicate"," first  "),{kind:"duplicate",name:"first"});
});

function dom(t){
    const nodes=new Map();
    class Node {
        constructor(tag,id){
            Object.assign(this,{tag,value:"",children:[],textContent:"",parentElement:{},classList:{toggle(){}}});
            if(id)nodes.set(id,this);
        }
        append(...kids){this.children.push(...kids);}
        replaceChildren(){this.children=[];}
        add(option){this.append(option);}
        setAttribute(){}
        querySelector(key){return nodes.get(key);}
        set innerHTML(html){
            assert.equal(this.tag,"dialog");
            new Node("form","form");
            for(const m of html.matchAll(/<(\w+) [^>]*?id="([^"]+)"/g))new Node(m[1],m[2]);
            nodes.set(this.id,this);
            nodes.get("manageViewKind").value="duplicate";
        }
        showModal(){this.open=true;}
        close(){this.open=false;this.onclose();}
        remove(){nodes.delete(this.id);}
    }
    globalThis.Option=class {constructor(text,value){this.text=text;this.value=value;}};
    globalThis.document={createElement:tag=>new Node(tag),body:new Node("body"),getElementById:id=>nodes.get(id)};
    t.after(()=>{delete globalThis.document;delete globalThis.Option;});
    return key=>nodes.get("manageView"+key);
}

test("deletion requires preview plus explicit confirmation; failure clears the token",async t=>{
    const el=dom(t);
    let count=0;
    manageViews(views,"tab",true,async()=>plan,async(action,token)=>{
        count++;
        assert.deepEqual(action,{kind:"delete"});
        assert.deepEqual(token,plan.token);
        if(count===1)throw Error("stale preview");
    });
    const kind=el("Kind"),confirm=el("Confirm"),apply=el("Apply");
    kind.value="delete";kind.onchange();
    await submit();
    assert.equal(el("Review").children[2].textContent,"<doc> · 2 个数据库块");
    assert.equal(apply.disabled,true);
    await apply.onclick();
    assert.equal(count,0);
    confirm.checked=true;confirm.onchange();
    await apply.onclick();
    assert.match(el("Error").textContent,/stale preview/);
    assert.equal(el("Dialog").open,true);
    assert.equal(confirm.checked,false);
    assert.equal(apply.hidden,true);
    await submit();
    confirm.checked=true;confirm.onchange();
    await Promise.all([apply.onclick(),apply.onclick()]);
    assert.equal(count,2);
    assert.equal(el("Dialog"),undefined);
});

test("input invalidates preview and cancel never commits",async t=>{
    const el=dom(t);
    let writes=0;
    manageViews(views,"tab",false,async()=>plan,async()=>writes++);
    assert.equal(el("Title").value,"a 副本");
    await submit();
    assert.equal(el("Review").hidden,false);
    el("Title").oninput();
    await el("Apply").onclick();
    assert.equal(el("Review").hidden,true);
    el("Cancel").onclick();
    assert.equal(el("Dialog"),undefined);
    assert.equal(writes,0);
});
