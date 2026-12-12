// Differential run against the trusted adjacent SiYuan sources, offline.
// The example below is the only plugin loaded into Node.
const assert=require("node:assert/strict");
const fs=require("node:fs");
const vm=require("node:vm");
const path=require("node:path");
const app=path.resolve(__dirname,"../../siyuanVIP/app");
const ts=require(path.join(app,"node_modules/typescript"));
const read=file=>fs.readFileSync(path.resolve(__dirname,"..",file),"utf8");
const original=file=>read(path.join(app,"src",file+".ts"));
function load(source,deps={}){
    const exports={};
    const {outputText}=ts.transpileModule(source,{compilerOptions:{
        target:ts.ScriptTarget.ES2022,module:ts.ModuleKind.CommonJS
    }});
    vm.runInNewContext(outputText,{require:()=>deps,exports,EventTarget,CustomEvent},{timeout:2000});
    return exports;
}
const core=load(original("plugin/EventBusCore"));
const {subMenu}=load(original("menus/Menu").match(/export class subMenu \{[^]*?\n\}/)[0]);
const {emitOpenMenu}=load(original("plugin/EventBus"),{...core,subMenu});
const code=read("examples/event-plugin/index.js");
const options={name:"obobsang-events",i18n:JSON.parse(read("examples/event-plugin/i18n/zh_CN.json"))};
const content={kind:"open-menu-content"};
const block={kind:"click-blockicon",id:"20261001000000-text001",block_type:"NodeParagraph"};
function trace(EventBus){
    const bus=new EventBus();
    const log=[];
    const removed=()=>log.push("unexpected");
    let held;
    const listener=function(e){
        held=e;
        // Node clears currentTarget on the outer event after a nested emit.
        if(e.detail!==1)assert.equal(this,e.currentTarget);
        assert.equal(e.target,this);
        assert.equal(e.type,"demo");
        assert.equal(e.cancelable,true);
        log.push(e.detail);
        bus.off("demo",removed);
        if(e.detail===1)e.preventDefault();
    };
    bus.once("demo",()=>log.push("inner",bus.emit("demo",2)));
    bus.on("demo",listener);
    bus.once("demo",listener);
    bus.on("demo",removed);
    log.push(bus.emit("demo",1),held.defaultPrevented,held.currentTarget===null,bus.emit("demo",3));
    bus.off("demo",listener);
    bus.on("demo",e=>{log.push(e.detail);e.stopImmediatePropagation();});
    bus.once("demo",removed);
    log.push(bus.emit("demo"));
    return log;
}
function reference(scope,text){
    const range={toString:()=>text,collapsed:!text};
    const protyle={toolbar:{range}};
    const messages=[];
    let replacement=null;
    const api={Plugin:class {
        eventBus=new core.EventBus();
        i18n=options.i18n;
        addCommand(command){this.command=command;}
    },insertContent(args){assert.equal(args.range,range);replacement=args.data;},
    showMessage:s=>messages.push(s)};
    const mod={};
    vm.runInNewContext(code,{module:mod,require:()=>api},{timeout:2000});
    const plugin=new mod.exports();
    plugin.onload();
    const detail=scope===block ? {protyle,blockElements:[{dataset:{type:block.block_type},
        textContent:text,getAttribute:key=>key==="data-node-id"?block.id:null}]} :
        {range,protyle,element:{textContent:text}};
    const items=emitOpenMenu({type:scope.kind,detail,appendToMenu:false});
    const rows=[],actions=[];
    function visit(list,depth=0){
        for(const item of list){
            rows.push({role:item.submenu?"heading":item.type==="separator"?"separator":"item",
                text:item.label||"",enabled:Boolean(item.click&&!item.disabled),depth});
            actions.push(item.click);
            if(item.submenu)visit(item.submenu,depth+1);
        }
    }
    visit(items);
    plugin.onunload();
    assert.equal(core.hasPluginSubscriber(scope.kind),false);
    return {rows,click(i){
        replacement=null;
        messages.length=0;
        actions[i]();
        return {replacement,messages:[...messages]};
    }};
}
function local(scope,text,expected=null,index=null,selected=null){
    const ctx=vm.createContext(Object.create(null));
    const host=type=>vm.runInContext(read("src/plugin_"+type+".js"),ctx);
    return host("host")(code,JSON.stringify(options),selected,"{}",text,{
        eventHost:host("events"),panelHost:host("panel"),settingsHost:host("settings"),
        menu:selected?null:JSON.stringify({scope,expected,index})
    }).then(JSON.parse);
}
(async()=>{
    const events=vm.runInNewContext(read("src/plugin_events.js"))(null);
    assert.deepEqual(trace(events.EventBus),trace(core.EventBus));
    for(const [scope,text] of [[content,"a😀<&"],[content,""],[block,"a😀<&"]]){
        const native=reference(scope,text);
        const {panel,replacement,commands}=await local(scope,text);
        assert.deepEqual(panel.rows,native.rows);
        assert.equal(replacement,null);
        assert.deepEqual(commands,[]);
        for(const [i,row] of native.rows.entries()){
            if(!row.enabled){
                await assert.rejects(local(scope,text,panel,i));
                continue;
            }
            const {replacement,messages}=await local(scope,text,panel,i);
            assert.deepEqual({replacement,messages},native.click(i));
            const fake=structuredClone(panel);
            fake.rows[i].text+="!";
            await assert.rejects(local(scope,text,fake,i));
            if(scope===content&&i===0){
                const command=await local(scope,text,null,null,"quote");
                assert.equal(replacement,command.replacement);
            }
        }
    }
    console.log("SiYuan EventBus, emitOpenMenu and subMenu agree on the example and event traces.");
})().catch(e=>{console.error(e);process.exitCode=1;});
