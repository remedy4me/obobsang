// Exercise the actual manager against a minimal inert DOM and an in-memory API.
import assert from "node:assert/strict";
import fs from "node:fs";
const read=file=>fs.readFileSync(new URL("../ui/"+file,import.meta.url),"utf8");
const moduleUrl=s=>"data:text/javascript;base64,"+Buffer.from(s).toString("base64");
const url=moduleUrl(read("plugins.js").replace(/"\.\/(plugin-(?:store|panels)\.js)"/g,
    (_,file)=>JSON.stringify(moduleUrl(read(file)))));
const {openPlugins}=await import(url);

class El{
    children=[];
    dataset={};
    disabled=false;
    value="";
    text="";
    constructor(tag){this.tag=tag;}
    set innerHTML(_){throw Error("unexpected markup");}
    set textContent(v){this.children=[];this.text=v;}
    get textContent(){return this.text+this.children.map(c=>c.textContent).join("");}
    setAttribute(k,v){this[k]=v;}
    append(...items){for(const item of items){item.parent=this;this.children.push(item);}}
    replaceChildren(...items){this.children=[];this.append(...items);}
    remove(){this.parent.children=this.parent.children.filter(n=>n!==this);}
    after(n){this.parent.append(n);}
    *walk(){
        yield this;
        for(const child of this.children)yield *child.walk();
    }
    querySelectorAll(){return [...this.walk()].filter(n=>["input","button"].includes(n.tag)&&!n.disabled);}
    contains(n){return [...this.walk()].includes(n);}
    showModal(){}
    closest(){return null;}
    focus(){document.activeElement=this;}
    scrollIntoView(){}
    click(){
        if(this.disabled) return;
        if(this.type==="submit")return this.parent.onsubmit({preventDefault(){}});
        return this.onclick();
    }
}
const body=new El("body");
globalThis.document={body,activeElement:body,createElement:t=>new El(t),querySelector:()=>null};
const find=key=>[...body.walk()].find(n=>n.id===key||n.className===key);
const click=k=>find(k).click();
function path(v){
    find("pluginPath").value=v;
    find("pluginPath").oninput();
}
const incoming={name:"demo",title:"<script>x</script>",author:"x\u202ey",version:"2",enabled:false};
const old={...incoming,author:"A",version:"1",storage:{keys:1,bytes:34,token:"one"},enabled:true};
let current=old, writes=0, stale=true;
async function api(op,data){
    if(op==="plugins")return [current];
    if(op==="inspect_plugin_package"){
        assert.equal(data.path,"/test.zip");
        return {archive:true,package:incoming,current,digest:"digest",kernel:true,same:current.version==="2",script_bytes:42};
    }
    if(op==="apply_plugin_package"){
        assert.deepEqual(data,{name:"demo",path:"/test.zip",digest:"digest",token:"one"});
        if(stale)throw Error("changed");
        writes++;
        current={...incoming,previous:{...old,digest:"abcdef"},storage:{...old.storage,token:"two"}};
        return current;
    }
    if(op==="rollback_plugin"){
        assert.deepEqual(data,{name:"demo",token:"two"});
        writes++;
        current={...old,enabled:false};
        return current;
    }
    throw Error("unexpected action "+op);
}
await openPlugins(api);
path("/test.zip");
await click("pluginInstall");
const text=find("pluginReview").textContent;
assert(text.includes("署名发生变化") && text.includes("<script>x</script>") && text.includes("内核插件"));
assert(!text.includes("\u202e") && ![...body.walk()].some(n=>n.tag==="script"));
const oldApply=find("pluginReviewApply");
path("/other.zip");
await oldApply.click();
assert(!find("pluginReview") && !writes);
path("/test.zip");
await click("pluginInspect");
await click("pluginReviewApply");
assert(find("pluginError").textContent.includes("changed"));
assert.equal(find("pluginPath").value,"/test.zip");
assert(!find("pluginReview") && !writes);
stale=false;
await click("pluginInstall");
const apply=find("pluginReviewApply");
await Promise.all([apply.click(),apply.click()]);
assert.equal(writes,1);
assert(find("plugin-load").disabled);
path("/test.zip");
await click("pluginInspect");
assert(find("pluginReview") && !find("pluginReviewApply"));
click("pluginReviewCancel");
click("plugin-rollback");
click("plugin-cancel");
assert.equal(writes,1);
click("plugin-rollback");
await click("plugin-confirm");
assert.equal(writes,2);
assert.equal(current.version,"1");
console.log("Plugin package review, invalidation, rollback and failure recovery passed.");
