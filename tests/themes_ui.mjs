import fs from "node:fs";
import assert from "node:assert/strict";
const module=async name=>import("data:text/javascript;base64,"+fs.readFileSync(new URL("../ui/"+name+".js",import.meta.url)).toString("base64"));
const {normalize,contrast,importTheme,forget,render,readable,selected}=await module("theme-library");
const {highlightCode}=await module("code-highlight");
function vars(state,scheme){
    const values={};
    const root={dataset:{},style:{setProperty:(n,v)=>values[n]=v,removeProperty:n=>delete values[n]}};
    render(root,state,scheme);
    return values;
}
function readableText(colors){
    for(const bg of ["paper","side","active"]){
        for(const fg of ["ink","reference","link","file","strong","em","muted"]){
            assert(contrast(colors[bg],colors[fg])>=4.5,bg+" "+fg);
        }
    }
    assert(contrast(colors.ink,colors.inline)>=4.5);
    assert(contrast(colors.mark,colors.markInk)>=4.5);
    assert(contrast(colors.accent,"#ffffff")>=4.5);
}
if(process.argv.includes("--native")){
    const {settings,themes,results}=JSON.parse(fs.readFileSync(0,"utf8"));
    const state=normalize();
    assert.deepEqual([state.mode==="system",results[0].name,results[2].name,state.code.light,state.code.dark],settings);
    for(const [name,[ink,paper]] of Object.entries(themes)){
        state.code.light=name;
        const values=vars(state,"light");
        assert.equal(values["--code-ink"],ink);
        assert.equal(values["--code-paper"],paper==="#fff"?"#ffffff":paper);
        for(const kind of ["string","number","keyword","comment","ink"])assert(contrast(values["--code-"+kind],values["--code-paper"])>=4.5);
    }
    for(const item of results){
        const mode=item.light?"light":"dark";
        const colors=readable(item[mode],mode);
        assert.equal(colors.paper,item[mode].paper);
        assert.equal(colors.ink,item[mode].ink);
        readableText(colors);
    }
}
const old=normalize({mode:"dark",palette:"ocean",size:20,width:720});
assert.deepEqual(old.palettes,{light:"ocean",dark:"ocean"});
assert.equal(old.size,20);
const custom=normalize({palette:"custom",custom:{accent:"#fff",ink:"#123",paper:"#eee"}});
assert.equal(vars(custom,"light")["--ink"],"#112233");
const bad={name:"bad",title:"x",version:"v",light:{accent:"url(x)"},dark:null};
assert.throws(()=>importTheme(old,bad,"dark"));
const neutral={name:"daylight",title:"Light",version:"1",light:{accent:"#fff",paper:"#ccc",ink:"#ccc",muted:"#ccc",active:"#999",mark:"#aaa",markInk:"#aaa",side:"#888",line:"var(--evil)"}};
importTheme(old,neutral,"dark");
assert.equal(old.mode,"light");
assert.equal(old.palettes.dark,"ocean");
assert.equal(old.palettes.light,"local:daylight");
assert.equal(selected(old,"light").version,"1");
assert(!JSON.stringify(old).includes("evil"));
importTheme(old,{...neutral,version:"2"},"light");
assert.equal(old.themes.length,1);
assert.equal(selected(old,"light").version,"2");
assert.deepEqual(normalize(JSON.parse(JSON.stringify(old))),old);
forget(old,"light");
assert.equal(old.palettes.light,"jade");
assert.equal(old.palettes.dark,"ocean");
for(let i=0;i<12;i++)importTheme(old,{...neutral,name:"theme"+i},"light");
assert.throws(()=>importTheme(old,neutral,"light"));
for(const scheme of ["light","dark"]){
    readableText(readable(neutral.light,scheme));
    for(let i=0;i<255;i+=5){
        const s=i.toString(16).padStart(2,"0");
        const value="#"+s.repeat(3);
        readableText(readable({accent:value,ink:value,muted:value,active:value,paper:value,side:value,mark:value,markInk:value},scheme));
    }
}
const unsafe=normalize({code:{light:"__proto__"},palette:"toString",line:"url(x)",size:1e10,themes:[bad]});
assert.deepEqual(unsafe,normalize());
globalThis.document={
    createElement(tag){assert.equal(tag,"span");return {set innerHTML(_){throw Error("markup");}};},
    createDocumentFragment(){return {items:[],append(value){this.items.push(value);}};}
};
function scan(text,language,editable=false){
    const node={textContent:text,closest:()=>editable,parentElement:{tagName:"PRE",classList:{add(){}}},
      replaceChildren(fragment){this.items=fragment.items;}};
    highlightCode(node,language);
    if(node.items)assert.equal(node.items.map(el=>typeof el==="string"?el:el.textContent).join(""),text);
    return node.items;
}
for(const [lang,src] of [["rust","fn main(){ let n = 4; /* 💡 */ }"],["js",'const x="<img src=x>";\r\n// example'],["python","if True: # 注释\n    return 2"],["SQL","SELECT * FROM books WHERE n=1; -- x"],["json",'{"k":true}'],["bash","if test; then echo 1; fi"]]){
    assert(scan(src,lang).some(el=>el.className==="syntax-keyword"));
    assert(!scan(src,lang,true));
    assert(!scan(src,"unrecognized"));
}
assert(!scan("const ".repeat(1300),"js"));
assert(!scan("x".repeat(65537)+"const","js"));
console.log("Appearance migration, constrained palette, text contrast and lossless code highlighting passed.");
