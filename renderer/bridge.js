// Only the upstream renderer's kernel transport is redirected. Its editor,
// workspace, layout, styles, command registry and menus are upstream modules.
"use strict";
(()=>{
    const invoke=(command,args)=>window.__TAURI__.core.invoke(command,args);
    const trace=text=>invoke("renderer_report",{text:String(text).slice(0,2000)}).catch(()=>{});
    window.addEventListener("error",e=>{
        const url=e.target?.src || e.target?.href;
        trace(url?"resource":"error");
    },true);
    window.addEventListener("unhandledrejection",()=>trace("rejection"));
    window.addEventListener("paste",event=>{
        if(event.isTrusted) trace(event.clipboardData?.files.length?"paste-files":"paste");
    },true);
    Object.defineProperty(window,"obobsangPasteImage",{value:async()=>{
        try {
            const bytes=await invoke("renderer_paste_image",{});
            trace("paste-received");
            if(bytes?.byteLength)return new File([bytes],"image.png",{type:"image/png"});
        } catch { trace("paste-denied"); }
        return null;
    }});
    const original=window.fetch.bind(window);
    const channels=new Set();
    const treeChange=/^\/api\/(?:filetree\/(?:createDocByParent|createDailyNote|renameDoc|removeDocs?|moveDocs|reorderDocs)|notebook\/(?:createNotebook|renameNotebook|openNotebook|closeNotebook|removeNotebook|reorder|changeSortNotebook|setNotebookIcon)|history\/rollback(?:Notebook|Doc)History|attr\/setBlockAttrs)$/;
    function notify(cmd,data,skip) {
        const message=JSON.stringify({code:0,cmd,data,msg:"",reqId:0});
        for (const channel of channels) {
            if (channel.readyState!==WebSocket.OPEN || channel.id===skip) continue;
            try { channel.onmessage?.(new MessageEvent("message",{data:message})); }
            catch { trace("error"); }
        }
    }
    function afterWrite(path,body,result) {
        if (result.code!==0) return;
        if (path==="/api/notebook/closeNotebook" || path==="/api/notebook/removeNotebook") {
            notify(path.endsWith("closeNotebook")?"closeBox":"removeBox",{box:body.notebook});
        } else if (path==="/api/filetree/updatePinnedDocs") {
            notify("pinnedDocsChanged",null);
        } else if (path==="/api/filetree/setDocSortMode") {
            notify("docSortModeChanged",{...result.data,scope:"document"});
        } else if (treeChange.test(path)) {
            notify("reloadFiletree",{});
        } else if (path==="/api/transactions" && Array.isArray(result.data)) {
            notify("transactions",result.data,body.session);
        }
    }
    // Preserve the submission order across asynchronous Tauri worker threads.
    // Reads already in flight are free to finish. New reads wait for the last save.
    let writes=Promise.resolve();
    const uploads=new Set();
    let failures=0, volatile=false;
    const failed=ret=>{
        failures++;
        if(!Number.isSafeInteger(ret?.obobsangRecovery)) volatile=true;
    };
    Object.defineProperty(window,"obobsangSaves",{value:Object.freeze({
        status:()=>({failures,volatile}),
        acknowledge:seen=>{if(seen===failures){failures=0;volatile=false;}},
        async drain(){
            // A completed upload can enqueue a transaction synchronously.
            let barrier;
            do {
                barrier=writes;
                await Promise.all([barrier,...uploads]);
            } while(barrier!==writes||uploads.size);
        }
    })});
    function dispatch(path,body) {
        const ready=writes.then(()=>invoke("renderer_request",{path,body}));
        if(path==="/api/transactions"||path==="/api/av/setAttrViewGroup") {
            ready.then(ret=>{ if(ret.code!==0) failed(ret); },()=>failed());
        }
        if (!/^\/api\/\w+\/(?:get|ls|list|search|check|fullTextSearch|render)/.test(path)) {
            writes=ready.then(()=>{},()=>{});
        }
        return ready;
    }
    async function request(input,init={}) {
        const url=new URL(typeof input==="string" ? input : input.url || input.href, location.href);
        if(url.host!==location.host || url.protocol!==location.protocol || !url.pathname.startsWith("/api/"))
            return original(input,init);
        init.signal?.throwIfAborted?.();
        let body={};
        if (typeof init.body==="string" && init.body) {
            body=JSON.parse(init.body);
        } else if (init.body) {
            return Response.json({code:-1,msg:"此文件操作暂未接入桌面内核",data:null});
        }
        const result=await dispatch(url.pathname,body);
        afterWrite(url.pathname,body,result);
        init.signal?.throwIfAborted?.();
        return new Response(JSON.stringify(result),{headers:{"Content-Type":"application/json;charset=utf-8"}});
    }
    Object.defineProperty(window,"obobsangRequest",{value:request});
    // Protyle uses XHR for file[] uploads. Keep its callbacks, progress and
    // insertion logic, and transport only the manifest and raw image bytes.
    class Upload {
        constructor(session) {
            this.session=session;
            this.upload={};
            this.readyState=XMLHttpRequest.UNSENT;
        }
        open(method,path) {
            const url=new URL(path,location.href);
            if(method!=="POST"||url.host!==location.host||url.protocol!==location.protocol||
                !["/upload","/api/asset/upload"].includes(url.pathname))throw Error("仅支持本地文档内上传");
            trace("upload-open");
            this.readyState=XMLHttpRequest.OPENED;
        }
        setRequestHeader() {} // No remote service or bearer token.
        send(form) {
            const job=this.uploadForm(form);
            uploads.add(job);
            job.then(()=>uploads.delete(job),()=>{uploads.delete(job);failed();});
        }
        async uploadForm(form) {
            try {
                if(this.readyState!==XMLHttpRequest.OPENED)throw Error();
                const files=form.getAll("file[]");
                const total=files.reduce((n,f)=>n+f.size,0);
                if(!files.length||files.length>32||total>32*1024*1024||
                    files.some(f=>!(f instanceof File)||f.size>16*1024*1024))throw Error();
                const header=new TextEncoder().encode(JSON.stringify({
                    id:form.get("id"),session:this.session,files:files.map(({name,size})=>({name,size}))
                }));
                const size=new DataView(new ArrayBuffer(4));
                size.setUint32(0,header.length,true);
                const payload=await new Blob([size,header,...files]).arrayBuffer();
                await writes;
                trace("upload-send");
                const result=await invoke("renderer_upload",payload);
                trace(result.code?"upload-failed":"upload-ok");
                if(result.code!==0)failed();
                this.upload.onprogress?.({lengthComputable:true,loaded:total,total});
                this.responseText=JSON.stringify(result);
                this.status=200;
            } catch {
                failed();
                trace("upload-error");
                this.status=400;
                this.responseText="图片上传失败。请检查文件格式、大小和目标文档。";
            }
            this.readyState=XMLHttpRequest.DONE;
            this.onreadystatechange?.();
        }
    }
    Object.defineProperty(window,"obobsangUpload",{value:Upload});
    // SiYuan's Model expects WebSocket-shaped session notifications. The
    // transport is local to the WebView and never opens a TCP socket.
    class LocalChannel extends EventTarget {
        constructor(url) {
            super();
            this.url=url;
            const query=new URL(url).searchParams;
            this.id=query.get("id");
            this.kind=query.get("type");
            channels.add(this);
            this.readyState=WebSocket.CONNECTING;
            queueMicrotask(()=>{
                if(this.readyState!==WebSocket.CONNECTING)return;
                this.readyState=WebSocket.OPEN;
                this.onopen?.(new Event("open"));
            });
        }
        send(data) {
            const message=JSON.parse(data);
            if(message.cmd==="ready")trace("ready");
        }
        close() {
            if(!channels.delete(this))return;
            this.readyState=WebSocket.CLOSED;
            if(this.kind==="protyle") {
                dispatch("/api/obobsang/closeEditor",{session:this.id}).catch(()=>{});
            }
            this.onclose?.(new CloseEvent("close",{wasClean:true,code:1000}));
        }
    }
    Object.defineProperty(window,"obobsangSocket",{value:LocalChannel});
    trace("bridge");
    window.addEventListener("DOMContentLoaded",()=>trace("DOM"));
})();
