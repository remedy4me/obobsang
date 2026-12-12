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
    const original=window.fetch.bind(window);
    const channels=new Set();
    const treeChange=/^\/api\/(?:filetree\/(?:createDocByParent|renameDoc|removeDocs?|moveDocs|reorderDocs)|notebook\/(?:createNotebook|renameNotebook|openNotebook|closeNotebook|removeNotebook|reorder|changeSortNotebook|setNotebookIcon)|history\/rollbackNotebookHistory|attr\/setBlockAttrs)$/;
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
        } else if (treeChange.test(path)) {
            notify("reloadFiletree",{});
        } else if (path==="/api/transactions" && Array.isArray(result.data)) {
            notify("transactions",result.data,body.session);
        }
    }
    // Preserve the submission order across asynchronous Tauri worker threads.
    // Reads already in flight are free to finish. New reads wait for the last save.
    let writes=Promise.resolve();
    function dispatch(path,body) {
        const ready=writes.then(()=>invoke("renderer_request",{path,body}));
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
