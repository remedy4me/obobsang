"use strict";

// Keep the upstream editor in charge of pending input, transaction queues,
// scroll positions and settings. A queue settling does not prove a save was
// accepted. Check the transport separately before acknowledging a close.
const invoke=(action,id)=>window.__TAURI__.core.invoke("renderer_close",{action,id});
async function recovery(op,id) {
    const response=await window.obobsangRequest("/api/obobsang/"+op+"Recovery",{
        method:"POST",body:JSON.stringify(id===undefined?{}:{id})
    });
    const result=await response.json();
    if(result.code!==0)throw Error("无法读取编辑恢复记录");
    return result.data;
}

async function flush(ui) {
    const previous=ui.settingSaveFailures();
    if(document.activeElement instanceof HTMLElement)document.activeElement.blur();
    await window.obobsangSaves.drain();
    const editors=ui.getAllEditor().filter(editor=>editor?.protyle?.wysiwyg);
    await Promise.all(editors.map(editor=>editor.flushPendingTransactions()));
    await window.obobsangSaves.drain();
    let saved=false;
    await ui.exportLayout({errorExit:false,cb:()=>{saved=true;}});
    await ui.flushSettingSaves(previous);
    await window.obobsangSaves.drain();
    if(!saved)throw Error("layout");
}

function installSaves(ui) {
    const {Dialog,confirmDialog,showMessage}=ui;
    let active, busy=false, composing=false;
    const problem=()=>showMessage("未能确认保存，已保留当前窗口。请检查编辑、存储空间及工作空间状态。",7000,"error");
    const readError=()=>showMessage("无法读取恢复记录。请检查文档是否仍在当前工作空间中打开。",6000,"error");

    async function review(startup=false) {
        try {
            if(active)return;
            const entries=await recovery("list");
            if(!entries.length) {
                if(!startup)showMessage("当前没有可查看的未确认编辑。");
                return;
            }
            if(active)return;
            const dialog=new Dialog({
                title:"未确认的编辑", width:"600px",
                content:'<div class="b3-dialog__content">'+
                    '<p>以下修改可能尚未写入文档。请与原文核对，需要时复制内容，确认后再删除记录。</p>'+
                    '<select class="b3-select fn__block" aria-label="恢复记录"></select>'+
                    '<div class="fn__hr"></div>'+
                    '<textarea class="b3-text-field fn__block" readonly style="height:32vh" aria-label="可复制的编辑内容"></textarea>'+
                    '<div class="fn__hr"></div><label><input type="checkbox"> 显示原始操作</label></div>'+
                    '<div class="b3-dialog__action"><button class="b3-button b3-button--outline" data-action="remove">删除这条记录</button>'+
                    '<div class="fn__flex-1"></div><button class="b3-button" data-action="done">保留并返回</button></div>',
                destroyCallback:()=>{active=undefined;}
            });
            active=dialog;
            const root=dialog.element;
            const select=root.querySelector("select");
            const text=root.querySelector("textarea");
            const raw=root.querySelector("input[type=checkbox]");
            for(const entry of entries) {
                const date=new Date(entry.created*1000).toLocaleString(document.documentElement.lang||"zh-CN");
                select.add(new Option("#"+entry.id+" · "+date+" · "+entry.title+" · "+entry.root,String(entry.id)));
            }
            let serial=0;
            const update=async()=>{
                const ticket=++serial;
                text.value="";
                try{
                    const entry=await recovery("get",Number(select.value));
                    if(ticket!==serial||active!==dialog)return;
                    // Only use inert text controls for notes and raw BlockDOM.
                    text.value=raw.checked||!entry.text?entry.source:entry.text;
                }catch{readError();}
            };
            select.onchange=raw.onchange=update;
            root.querySelector('[data-action="done"]').onclick=()=>dialog.destroy();
            root.querySelector('[data-action="remove"]').onclick=()=>{
                const id=Number(select.value);
                confirmDialog({title:"删除恢复记录",text:"此操作无法撤销。请先确认已保存需要的内容。",isDelete:true,
                    confirm:async()=>{
                        try{await recovery("remove",id);}catch{readError();return false;}
                        dialog.destroy();
                        await review(true);
                    }});
            };
            await update();
        }catch{readError();}
    }
    Object.defineProperty(window,"obobsangReview",{value:review});
    // WebKitGTK forwards keys from the native event queue asynchronously.
    // A click can overtake previously typed keys. Keep the editable focused
    // until that queue is quiet, then let Protyle drain its own input tasks.
    let activity=0;
    const mark=event=>{if(event.isTrusted)activity=performance.now();};
    for(const type of ["keydown","keyup","input","beforeinput","compositionend","paste"])
        document.addEventListener(type,mark,true);
    document.addEventListener("mousedown",event=>{
        if (event.button===0&&event.target instanceof Element&&event.target.closest("#closeWindow"))event.preventDefault();
    },true);
    async function settle(){
        const start=performance.now();
        let remaining;
        do {
            await new Promise(resolve=>window.setTimeout(resolve,remaining||40));
            if(performance.now()-start>3000)throw Error("input");
            remaining=Math.ceil(activity+120-performance.now());
        } while(remaining>0);
    }
    document.addEventListener("compositionstart",()=>{composing=true;},true);
    document.addEventListener("compositionend",()=>{composing=false;},true);
    async function withSaved(operation) {
        if(busy||composing)throw Error("请先完成当前操作或确认输入法中的文字。");
        busy=true;
        const body=document.body;
        const inert=body.inert;
        let timer;
        try {
            await settle();
            if(composing)throw Error("请先确认输入法中的文字。");
            if(document.activeElement instanceof HTMLElement)document.activeElement.blur();
            body.inert=true;
            try {
                await Promise.race([flush(ui),new Promise((_,reject)=>{
                    timer=window.setTimeout(()=>reject(Error("timeout")),30000);
                })]);
            } catch {
                throw Error("未能确认保存，操作已取消。请先检查当前编辑。");
            } finally {window.clearTimeout(timer);}
            if(window.obobsangSaves.status().failures)
                throw Error("部分编辑未保存，操作已取消。请先核对恢复记录。");
            return await operation();
        } finally {
            body.inert=inert;
            busy=false;
        }
    }
    Object.defineProperty(window,"obobsangWithSaved",{value:withSaved});
    async function close(id) {
        if(busy) {
            await invoke("cancel",id).catch(problem);
            return;
        }
        if(composing) {
            await invoke("cancel",id).catch(problem);
            showMessage("请先确认输入法中的文字，再关闭窗口。",5000);
            return;
        }
        busy=true;
        const body=document.body;
        const inert=body.inert;
        let timer;
        const reset=()=>{body.inert=inert;busy=false;};
        try {
            await settle();
            if(composing)throw Error("composition");
            if(document.activeElement instanceof HTMLElement)document.activeElement.blur();
            body.inert=true;
            await Promise.race([flush(ui),new Promise((_,reject)=>{
                timer=window.setTimeout(()=>reject(Error("timeout")),30000);
            })]);
            const {failures,volatile}=window.obobsangSaves.status();
            if(!failures) {
                await invoke("saved",id);
                return;
            }
            body.inert=inert;
            // A failed edit can be reviewed even after its original tab closed.
            // Never dismiss it silently or retry a stale write.
            await invoke("cancel",id);
            reset();
            confirmDialog({
                title:"部分编辑未保存",
                text:volatile?"有修改未能写入恢复记录，请先复制需要的内容。仍然关闭会丢失这些修改。":
                    "未确认的修改保存在本机。可以先查看，也可以下次启动时核对。",
                confirmLabel:"查看恢复记录",cancelLabel:"返回文档",
                confirm:()=>review(),
                extraAction:{label:volatile?"放弃未保存内容并退出":"保留记录并退出",callback:()=>{
                    confirmDialog({title:"关闭窗口",text:volatile?"未保存的内容将丢失，确认退出？":"保留本地恢复记录并退出？",
                        confirm:()=>{
                            window.obobsangSaves.acknowledge(failures);
                            return window.__TAURI__.core.invoke("renderer_window",{action:"close"});
                        }});
                }}
            });
        }catch{
            reset();
            await invoke("cancel",id).catch(()=>{});
            problem();
        }finally{window.clearTimeout(timer);}
    }
    Object.defineProperty(window,"obobsangClose",{value:close});
    invoke("ready",0).then(()=>review(true),problem);
}

exports.installSaves=installSaves;
exports.flush=flush;
