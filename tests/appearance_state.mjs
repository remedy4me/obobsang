// Exercise appearance workflow with an isolated, inert document and storage.
import assert from "node:assert/strict";
import fs from "node:fs";
const read=name=>fs.readFileSync(new URL("../ui/"+name+".js",import.meta.url),"utf8");
const moduleUrl=source=>"data:text/javascript;base64,"+Buffer.from(source).toString("base64");
const space={current:{id:"private-1"},channel:"test"};
const source=read("appearance")
    .replace('import {space} from "./spaces.js";',"const space="+JSON.stringify(space)+";")
    .replace(/"\.\/(code-highlight|theme-library)\.js"/g,(_,id)=>JSON.stringify(moduleUrl(read(id))));
const key="obobsang.appearance.v1.private-1";
const initial={mode:"system",palette:"ocean",size:19};
const data=new Map([[key,JSON.stringify(initial)]]);
let quota=false,ask;
globalThis.localStorage={
    getItem:k=>data.get(k)??null,
    setItem(k,v){if(quota)throw Error();data.set(k,v);}
};
const system={matches:false,addEventListener(_,fn){this.change=fn;}};
globalThis.matchMedia=()=>system;
globalThis.BroadcastChannel=class {postMessage(){}};
globalThis.Option=class {constructor(text,value){this.text=text;this.value=value;}};
globalThis.window={addEventListener(){},__TAURI__:{core:{invoke:async(_,args)=>ask(args.action)}}};
class El{
    constructor(tag){this.tagName=tag.toUpperCase();}
    children=[];
    dataset={};
    classList={add(){}};
    style={setProperty(k,v){this[k]=v;},removeProperty(k){delete this[k];}};
    setAttribute(k,v){this[k]=v;}
    append(...items){for(const n of items){if(n instanceof El)n.parentElement=this;this.children.push(n);}}
    add(option){this.append(option);}
    closest(){return null;}
    get firstElementChild(){return this.children[0];}
    replaceChildren(...items){this.children=[];this.append(...items);}
    find(id){if(id===this.id)return this;
        for(const c of this.children){const match=c.find?.(id);if(match)return match;}}
    remove(){this.parentElement.children=this.parentElement.children.filter(c=>c!==this);}
    showModal(){this.open=true;}
    close(){this.open=false;this.onclose();}
}
const root=new El("html"),body=new El("body");
globalThis.document={documentElement:root,body,createElement:tag=>new El(tag),
    createDocumentFragment:()=>new El("fragment"),getElementById:id=>body.find(id)};
const {openAppearance}=await import(moduleUrl(source));
const el=k=>body.find("appearance"+k);
const input=(k,v)=>{el(k).value=v;el(k).oninput?.({type:"input"});};
const save=()=>el("Save").parentElement.parentElement.onsubmit({preventDefault(){}});
assert.equal(root.dataset.palette,"ocean");
openAppearance();
assert.equal(el("Size").value,"19");
input("Palette","amber");
system.matches=true;
system.change();
assert.equal(root.dataset.palette,"ocean");
assert.equal(el("Palette").value,"ocean");
input("Palette","plum");
save();
assert.equal(data.size,1);
assert.deepEqual(JSON.parse(data.get(key)).palettes,{light:"amber",dark:"plum"});
const theme={name:"local",title:"Theme",version:"1",light:{paper:"#fff",ink:"#000",accent:"#111"}};
openAppearance();
ask=({path,op})=>{assert.equal(op,"inspect_theme");assert.equal(path,"/tmp/example");return theme;};
input("ThemePath","/tmp/example");
await el("ThemeLoad").onclick();
assert.equal(el("Mode").value,"light");
assert.equal(el("Palette").value,"local:local");
assert.equal(root.style["--paper"],"#ffffff");
quota=true;
save();
assert(el("Dialog").open);
quota=false;
save();
assert(!data.get(key).includes("/tmp"));
openAppearance();
el("Forget").onclick();
assert.equal(root.dataset.palette,"jade");
el("Undo").onclick();
assert.equal(root.dataset.palette,"local:local");
el("Cancel").onclick();
openAppearance();
el("Undo").onclick();
assert.equal(root.dataset.palette,"plum");
el("Cancel").onclick();
assert.equal(root.dataset.palette,"local:local");
openAppearance();
data.set(key,JSON.stringify({...initial,size:22}));
save();
assert(el("Dialog").open && el("Save").disabled);
el("Reload").onclick();
assert.equal(el("Size").value,"22");
let resolve;
ask=()=>new Promise(done=>{resolve=done;});
const late=el("ThemeLoad").onclick();
el("Cancel").onclick();
openAppearance();
resolve(theme);
await late;
assert.equal(root.dataset.palette,"ocean");
assert.equal(root.dataset.scheme,"dark");
el("Cancel").onclick();
console.log("Appearance preview, optimistic conflict, quota failure, late cancellation and saved undo passed.");
