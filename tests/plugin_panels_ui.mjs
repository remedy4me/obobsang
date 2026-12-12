// DOM contract test with inert nodes. No WebView or plugin scripts run here.
import assert from "node:assert/strict";
import fs from "node:fs";
const src=fs.readFileSync(new URL("../ui/plugin-panels.js",import.meta.url));
const {mountEntries,reconcileEntries,syncEntry}=await import("data:text/javascript;base64,"+src.toString("base64"));

class Node {
    children=[];
    style={};
    dataset={};
    constructor(tag){this.tag=tag;}
    set innerHTML(_){throw Error("unexpected HTML");}
    setAttribute(key,value){this[key]=value;}
    append(...items){for(const it of items){if(it instanceof Node)it.parent=this;this.children.push(it);}}
    replaceChildren(...items){this.children=[];this.append(...items);}
    after(n){this.parent.append(n);}
    remove(){this.parent.children=this.parent.children.filter(child=>child!==this);}
    querySelector(s){return this.find(n=>s.includes("."+n.className) && !!n.className && !n.disabled);}
    find(test){
        if(test(this))return this;
        for(const child of this.children)if(child instanceof Node){
            const match=child.find(test);
            if(match)return match;
        }
    }
    focus(){focus=this;}
    click(detail=0){if(!this.disabled)return this.onclick?.({detail});}
}
let focus;
const body=new Node("body"),header=new Node("header");
body.append(header);
globalThis.document={body,createElement:tag=>new Node(tag),querySelector:selector=>{
    assert.equal(selector,"aside > header");
    return header;
}};
const get=cls=>body.find(n=>n.className===cls);
const panel=()=>body.find(n=>n.id==="pluginPanel");
const bad='<img src=x onerror="alert(1)">';
const entry={role:"top",text:bad,enabled:true,depth:0};
const screen={kind:"home",entries:[entry],rows:[],title:""};
const menu={...screen,kind:"menu",rows:[{...entry,role:"item"}],title:bad};
const plugin={name:"example",enabled:true,storage:{token:"a"}};
let commits=0, clicks=0, cancelled=0;
async function api(method,args){
    if(method==="cancel_plugin_panel"){
        assert.equal(args.receipt,"grant");
        cancelled++;
        return;
    }
    if(method==="apply_plugin_panel"){
        assert.deepEqual(args,{receipt:"grant"});
        commits++;
        return {token:"b"};
    }
    assert.equal(method,"plugin_panel");
    if(!args.steps.length){
        assert.equal(args.token,commits?"b":"a");
        return {screen,messages:[]};
    }
    clicks++;
    if(args.steps.length===1){
        assert.deepEqual(args.steps,[{screen,index:0}]);
        return {screen:menu,messages:[bad]};
    }
    assert.deepEqual(args.steps,[{screen,index:0},{screen:menu,index:1}]);
    return {screen:menu,receipt:"grant",changes:[{key:"key.json",before:null,after:3}],messages:[bad]};
}
await mountEntries(api,plugin);
assert.equal(get("plugin-entry").textContent,bad);
await Promise.all([get("plugin-entry").click(),get("plugin-entry").click()]);
assert.equal(clicks,1);
assert.equal(panel().dataset.kind,"menu");
assert.equal(panel().tag,"div");
assert.equal(get("plugin-panel-message").textContent,bad);
assert.equal(get("plugin-panel-action").textContent,bad);
assert(!body.find(n=>n.tag==="img"));
await get("plugin-panel-action").click();
assert(get("plugin-panel-action").disabled);
await get("plugin-entry").click();
assert.equal(clicks,2);
assert.equal(focus,get("plugin-panel-reject"));
await assert.rejects(mountEntries(api,plugin));
get("plugin-panel-reject").click();
assert(!panel());
assert.equal(cancelled,1);
await get("plugin-entry").click();
await get("plugin-panel-action").click();
const apply=get("plugin-panel-apply");
apply.click(2);
assert.equal(commits,0);
apply.click();
apply.click();
await new Promise(resolve=>setImmediate(resolve));
assert.equal(commits,1);
assert.equal(cancelled,1);
assert(!get("plugin-entry"));
await get("plugin-entry-reload").click();
assert(!panel());
await get("plugin-entry").click();
syncEntry(plugin.name,"b");
assert(panel());
syncEntry(plugin.name,"newer");
assert(!panel() && !get("plugin-entry"));
await mountEntries(api,{...plugin,storage:{token:"b"}});
await get("plugin-entry").click();
await get("plugin-panel-action").click();
reconcileEntries([{...plugin,enabled:false}]);
assert.equal(cancelled,2);
assert(!panel() && !get("plugin-entry"));
console.log("Panel inert text, double activation, pending writes, stale data and disabling passed.");
