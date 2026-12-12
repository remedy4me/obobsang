"use strict";
const assert = require("node:assert/strict");
const {flush,installSaves}=require("./saves.js");

(async()=>{
    const log=[];
    global.HTMLElement=class {blur(){log.push("blur");}};
    const handlers=new Map();
    global.document={activeElement:new HTMLElement(),body:{inert:false},
        addEventListener(type,handler){handlers.set(type,handler);}};
    const results=[];
    let rejected=0;
    global.window={
        setTimeout,clearTimeout,
        obobsangRequest:async()=>({json:async()=>({code:0,data:[]})}),
        __TAURI__:{core:{invoke:async(name,args)=>results.push([name,args.action,args.id])}},
        obobsangSaves:{status:()=>({failures:rejected,volatile:false}),drain:async()=>{log.push("drain");}}
    };
    const editors=[1,2].map(id=>({protyle:{wysiwyg:{}},flushPendingTransactions:async()=>{
        log.push("begin"+id);
        await Promise.resolve();
        log.push("end"+id);
    }}));
    let confirm;
    const ui={
        getAllEditor:()=>[...editors,undefined],
        exportLayout:async({cb})=>{log.push("layout");cb();},
        flushSettingSaves:async count=>{log.push("settings"+count);},
        settingSaveFailures:()=>3,
        showMessage(){log.push("message");},
        confirmDialog(options){confirm=options;}
    };
    await flush(ui);
    assert.deepEqual(log,["blur","drain","begin1","begin2","end1","end2","drain","layout","settings3","drain"]);
    await assert.rejects(flush({...ui,exportLayout:async()=>{}}));
    installSaves(ui);
    assert.deepEqual(results.at(-1),["renderer_close","ready",0]);
    handlers.get("compositionstart")();
    await window.obobsangClose(1);
    assert.deepEqual(results.at(-1),["renderer_close","cancel",1]);
    await assert.rejects(window.obobsangWithSaved(()=>assert.fail("composition allowed backup")),/输入法/);
    handlers.get("compositionend")({isTrusted:false});
    rejected=1;
    await assert.rejects(window.obobsangWithSaved(()=>assert.fail("failed save allowed backup")),/编辑未保存/);
    assert.equal(document.body.inert,false);
    await window.obobsangClose(2);
    assert.deepEqual(results.at(-1),["renderer_close","cancel",2]);
    assert.equal(document.body.inert,false);
    assert.equal(typeof confirm.confirm,"function");
    rejected=0;
    assert.equal(await window.obobsangWithSaved(()=>{
        assert.equal(document.body.inert,true);
        assert.equal(log.at(-1),"drain");
        return "backup";
    }),"backup");
    assert.equal(document.body.inert,false);
    await window.obobsangClose(3);
    assert.deepEqual(results.at(-1),["renderer_close","saved",3]);
    assert.equal(document.body.inert,true);
    console.log("Editor flush, composition, save rejection and native close acknowledgement passed");
})().catch(error=>{console.error(error);process.exitCode=1;});
