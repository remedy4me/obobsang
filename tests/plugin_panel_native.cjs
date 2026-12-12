// Offline differential fixture: run only the checked-in example, never a
// user-supplied plugin. The reference is the adjacent trusted SDK source.
const assert = require("node:assert/strict");
const path = require("node:path");
const vm = require("node:vm");
const fs = require("node:fs");
const app = path.resolve(__dirname, "../../siyuanVIP/app");
const ts = require(path.join(app,"node_modules/typescript"));
const read = file=>fs.readFileSync(path.resolve(__dirname,"..",file),"utf8");
const original = file=>read(path.join(app,"src",file+".ts"));
const code=read("examples/panel-plugin/index.js");
const name="obobsang-reading";
const i18n=JSON.parse(read("examples/panel-plugin/i18n/zh_CN.json"));

class Element {
    attributes=new Map();
    classList={add(){}};
    setAttribute(key,value){this.attributes.set(key,value);}
    getAttribute(key){return this.attributes.get(key)??null;}
    getBoundingClientRect(){return {left:0,bottom:0};}
    replaceChildren(...nodes){this.children=nodes;}
    addEventListener(type,fn){this[type]=fn;}
}
const document = {createElement:()=>new Element()};
const menu={element:new Element(),remove(){this.items=[];},addItem(o){this.items.push(o);},popup(){this.open=true;}};
const window={siyuan:{config:{fileTree:{openFilesUseCurrentTab:false}},menus:{menu}}};
function load(source,deps,extra={}){
    const exports={};
    const compiled=ts.transpileModule(source,{compilerOptions:{
        target:ts.ScriptTarget.ES2020,module:ts.ModuleKind.CommonJS
    }});
    vm.runInNewContext(compiled.outputText,{require:()=>deps,exports,window,document,...extra},{timeout:2000});
    return exports;
}
const {Custom}=load(original("layout/dock/Custom"),{Model:class {}});
const {Plugin}=load(original("plugin/index"),{
    Custom,isMobile:()=>false,isWindow:()=>false,isSettingsWindow:()=>false,
    getPluginTopBarEntryKey:(name,id)=>name+id,setTopBarContextMenu:(el,fn)=>el.context=fn,
    applyTopBarEntryVisibility(){},resizeTopBar(){},setTabPosition(){},setCustomTabOwner(){},
    updatePluginKeymap:()=>({default:""}),addPluginDock(){},removePluginDock(){}
});
const {Menu}=load(original("plugin/Menu"),{});
const api=original("plugin/API");
const desktop=api.match(/openTab = \(options: \{[^]*?\n\};/);
assert(desktop,"expected desktop openTab");
let plugin,tab,notification,saved;
const {openTab}=load("let openTab;\n"+desktop[0]+"\nexports.openTab=openTab;",{},{
    openFile({custom}){
        tab=plugin.models[custom.id]({tab:{panelElement:new Element()},data:custom.data});
        return Promise.resolve(tab);
    }
});
async function native(){
    const mod={};
    vm.runInNewContext(code,{module:mod,document,require:id=>{
        assert.equal(id,"siyuan");
        return {Plugin,Menu,openTab,showMessage:msg=>notification=msg};
    }},{timeout:2000});
    // Skip app construction and disk access. Use the real registration and
    // dispatch methods with an in-memory surface and a synthetic file.
    plugin=Object.assign(Object.create(mod.exports.prototype),{
        name,i18n,app:{},topBarIcons:[],customTopBarElements:new WeakSet(),docks:{},models:{},
        loadData:async()=>null,saveData:async(key,data)=>{saved={[key]:JSON.stringify(data)};},addCommand(){}
    });
    await plugin.onload();
    const [top]=plugin.topBarIcons;
    const dock=plugin.docks[name+"reading"];
    const side=dock.model({tab:{panelElement:new Element()}});
    const texts=model=>model.element.children.map(e=>e.textContent);
    await top.onclick({currentTarget:top});
    assert(menu.open);
    const [link,separator,quick]=menu.items;
    assert.equal(separator.type,"separator");
    const labels=[link.label,"",quick.label,...quick.submenu.map(item=>item.label)];
    await link.click();
    const result={
        entries:[top.getAttribute("aria-label"),top.getAttribute("aria-label"),dock.config.title],
        dock:texts(side),menu:labels,disabled:quick.submenu[1].disabled,tab:texts(tab)
    };
    await tab.element.children[2].click();
    top.context(new Menu());
    return {...result,saved,notification,updated:texts(tab),reset:menu.items[0].label};
}
async function run(steps){
    const ctx=vm.createContext(Object.create(null));
    const invoke=vm.runInContext(read("src/plugin_host.js"),ctx);
    const hosts={panel:JSON.stringify(steps),panelHost:vm.runInContext(read("src/plugin_panel.js"),ctx),
        eventHost:vm.runInContext(read("src/plugin_events.js"),ctx),
        settingsHost:vm.runInContext(read("src/plugin_settings.js"),ctx)};
    return JSON.parse(await invoke(code,JSON.stringify({name,i18n}),null,"{}",null,hosts));
}
async function local(){
    const home=(await run([])).panel;
    const top={screen:home,index:0};
    const menu=(await run([top])).panel;
    const dock=(await run([{screen:home,index:2}])).panel;
    const context=(await run([{screen:home,index:1}])).panel;
    const link={screen:menu,index:3};
    const tab=(await run([top,link])).panel;
    const action=await run([top,link,{screen:tab,index:5}]);
    const texts=view=>view.rows.map(r=>r.text);
    return {entries:home.entries.map(e=>e.text),dock:texts(dock),menu:texts(menu),disabled:!menu.rows[4].enabled,
        tab:texts(tab),saved:action.files,notification:action.messages[0],updated:texts(action.panel),reset:context.rows[0].text};
}
(async()=>{
    const expected=await native();
    assert.deepEqual(await local(),expected);
    console.log("SiYuan desktop Plugin, Menu, Custom, openTab and reading example agree.");
})().catch(e=>{console.error(e);process.exitCode=1;});
