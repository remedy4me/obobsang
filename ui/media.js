// Only the Rust resolver interprets HTML, chooses scoped assets and parses
// time fragments. These helpers merely decide which nodes get a local control.
export function candidate(node) {
    if (node.Type==="NodeAudio" || node.Type==="NodeVideo") return true;
    let href;
    if (node.Type==="NodeTextMark" && String(node.TextMarkType).split(/\s+/).includes("a"))
        href=node.TextMarkAHref;
    if (node.Type==="NodeLink")
        href=node.Children?.find(child=>child.Type==="NodeLinkDest")?.Data;
    return typeof href==="string" && /^assets\/[^?#]+\.(?:wav|mp3|ogg|oga|m4a|aac|flac|mp4|webm|mov|mkv|weba)(?:[?#]|$)/i.test(href);
}
export function clock(seconds) {
    if (!Number.isFinite(seconds) || seconds<0) return "--:--";
    const sum=Math.floor(seconds);
    const pad=n=>String(n).padStart(2,"0");
    return (sum>=3600 ? pad(Math.floor(sum/3600))+":" : "")+pad(Math.floor(sum/60)%60)+":"+pad(sum%60);
}
export function limits(info,duration,resume) {
    const start=(info.start_ms??0)/1000;
    const end=Math.min(duration,(info.end_ms??Infinity)/1000);
    if (!Number.isFinite(duration) || duration<=0 || !(start>=0 && start<end))
        throw Error("媒体时长无效或标记超出播放范围。");
    const position=info.start_ms===null && resume>0 && resume<end-0.1 ? resume : start;
    return {start,end,position};
}
export function nodePath(doc,node) {
    const path=[];
    function visit(parent) {
        if (path.length>96 || !Array.isArray(parent.Children)) return false;
        for (const [index,child] of parent.Children.entries()) {
            path.push(index);
            if (child===node || visit(child)) return true;
            path.pop();
        }
        return false;
    }
    if (!visit(doc)) throw Error("媒体所在的段落已变化，请重新打开文档。");
    return path;
}

function button(text) {
    const el=document.createElement("button");
    el.type="button";
    el.textContent=text;
    return el;
}
function span(name) {
    const el=document.createElement("span");
    el.className=name;
    return el;
}

// One player per reader, no detached element or unbounded object URL cache.
// A late IPC result cannot restart a closed or replaced player.
export function mediaReader({api,identity,save,download,bytes}) {
    let active, doc, key;
    const positions=new Map();
    const stale=()=>!key || identity()?.id!==key.id || identity()?.revision!==key.revision;
    function close() {
        if (!active) return;
        const {player,source,signal,body,opener,observer,remember}=active;
        active=null;
        signal.abort();
        observer.disconnect();
        remember?.();
        if (player) {
            player.pause();
            player.removeAttribute("src");
            player.load();
        }
        if (source) URL.revokeObjectURL(source);
        body.replaceChildren();
        opener.hidden=false;
        opener.setAttribute("aria-expanded","false");
    }
    function reset() { close(); key=null; doc=null; }
    window.addEventListener("pagehide",reset);
    document.addEventListener("visibilitychange",()=>{ if (document.hidden) active?.player?.pause(); });

    async function open(node,opener,body) {
        if (!body.isConnected) return;
        close();
        const signal=new AbortController();
        const observer=new MutationObserver(()=>{
            if (active===state && !body.isConnected) close();
        });
        const state=active={signal,observer,opener,body};
        const alive=()=>active===state && body.isConnected;
        observer.observe(document.getElementById("reader"),{subtree:true,childList:true});
        const status=span("mediaStatus");
        status.textContent="正在检查本地文件…";
        const exit=button("关闭");
        exit.className="mediaClose";
        exit.onclick=()=>{close();opener.focus({preventScroll:true});};
        opener.hidden=true;
        opener.setAttribute("aria-expanded","true");
        body.replaceChildren(status,exit);
        const fail=message=>{
            if (!alive()) return;
            close();
            const error=span("mediaError");
            error.setAttribute("role","alert");
            error.textContent=String(message);
            body.replaceChildren(error);
        };
        try {
            if (stale()) throw Error("文档已更新，请重新打开后播放。");
            const request={...key,path:nodePath(doc,node)};
            const info=await api("media_info",request);
            if (!alive()) return;
            if (stale()) throw Error("文档已更新，请重新打开后播放。");
            const player=state.player=document.createElement(info.mime.startsWith("video/")?"video":"audio");
            if (!player.canPlayType(info.mime)) throw Error("此设备缺少对应的音视频解码器 · "+info.mime);
            const input={...request,token:info.token};
            status.textContent="正在读取媒体…";
            const data=await bytes(input);
            if (!alive()) return;
            if (stale()) throw Error("文档已更新，请重新打开后播放。");
            const url=state.source=URL.createObjectURL(new Blob([data],{type:info.mime}));
            const title=span("mediaName");
            title.textContent=info.name;
            const head=span("mediaHead");
            head.append(title,exit);
            const controls=span("mediaTools");
            const back=button("−5 秒"), forward=button("+5 秒"), annotate=button("记录此刻");
            const speed=document.createElement("select");
            speed.setAttribute("aria-label","播放速度");
            for (const rate of [0.75,1,1.25,1.5,2]) speed.append(new Option(rate+"×",String(rate),rate===1,rate===1));
            const file=button("下载");
            file.onclick=()=>download(info.asset);
            file.title="保存至下载目录";
            controls.append(back,forward,speed,annotate,file);
            const box=span("mediaCaption");
            box.hidden=true;
            const caption=document.createElement("input");
            caption.placeholder="时间标记说明（可选）";
            caption.setAttribute("aria-label","时间标记说明");
            caption.maxLength=120;
            const commit=button("追加到文末"), cancel=button("取消");
            box.append(caption,commit,cancel);
            const frame=span("mediaFrame");
            frame.append(head,player,controls,status,box);
            body.replaceChildren(frame);
            player.controls=true;
            player.preload="auto";
            player.setAttribute("playsinline","");
            player.setAttribute("disableremoteplayback","");
            player.setAttribute("controlslist","noremoteplayback");
            player.setAttribute("aria-label",info.name);
            const on=(event,fn)=>player.addEventListener(event,fn,{signal:signal.signal});
            let range, captured, timer;
            const storage=request.id+":"+info.asset;
            state.remember=()=>{
                if (!range || info.start_ms!==null) return;
                positions.delete(storage);
                if (player.currentTime>0 && !player.ended && player.currentTime<range.end-0.1)
                    positions.set(storage,player.currentTime);
                if (positions.size>32) positions.delete(positions.keys().next().value);
            };
            const update=()=>{
                if (!alive() || !range) return;
                status.textContent=(player.paused?"已暂停 · ":"播放中 · ")+clock(player.currentTime)+" / "+clock(player.duration)+
                    (info.end_ms!==null?" · 片段 "+clock(range.start)+" – "+clock(range.end):"");
                if (info.end_ms!==null && player.currentTime>=range.end && !player.paused) {
                    player.pause();
                    if (player.currentTime>range.end+0.02) player.currentTime=range.end;
                }
            };
            const seek=value=>{ if (range) player.currentTime=Math.max(range.start,Math.min(range.end,value)); };
            const enable=ok=>{back.disabled=forward.disabled=annotate.disabled=speed.disabled=!ok;};
            enable(false);
            back.onclick=()=>seek(player.currentTime-5);
            forward.onclick=()=>seek(player.currentTime+5);
            speed.onchange=()=>{player.playbackRate=Number(speed.value);};
            annotate.onclick=()=>{
                player.pause();
                captured=Math.min(Math.floor(player.currentTime*1000),Math.ceil(range.end*1000)-1);
                captured=Math.max(info.start_ms??0,captured);
                box.hidden=false;
                caption.placeholder=clock(captured/1000)+" · 说明（可选）";
                caption.focus();
            };
            cancel.onclick=()=>{box.hidden=true;caption.value="";annotate.focus();};
            commit.onclick=async()=>{
                if (commit.disabled || box.hidden || captured===undefined) return;
                commit.disabled=true;
                try { await save({...input,ms:captured,caption:caption.value}); }
                finally {commit.disabled=false;}
            };
            caption.onkeydown=event=>{
                if (event.isComposing) return;
                if (event.key==="Enter" || event.key==="Escape") {
                    event.preventDefault();event.stopPropagation();
                    (event.key==="Enter"?commit:cancel).click();
                }
            };
            on("loadedmetadata",()=>{
                if (!alive()) return;
                try {
                    range=limits(info,player.duration,positions.get(storage));
                    seek(range.position);
                    enable(true);
                    update();
                } catch(error){fail(error);}
            });
            on("error",()=>fail("播放失败。文件可能损坏，或系统不支持此编码。"));
            on("play",()=>{
                if (range && (player.currentTime>=range.end-0.02 || player.currentTime<range.start)) seek(range.start);
                update();
            });
            on("seeking",()=>{
                if (range && (player.currentTime<range.start-0.01 || player.currentTime>range.end+0.01))
                    seek(player.currentTime);
            });
            for (const name of ["pause","timeupdate","seeked","ended"]) on(name,update);
            status.textContent="正在加载媒体信息…";
            timer=setTimeout(()=>{if (!range) fail("媒体加载超时，请检查文件和系统解码器。");},15000);
            signal.signal.addEventListener("abort",()=>clearTimeout(timer),{once:true});
            player.src=url;
            player.load();
        } catch(error){fail(error);}
    }
    function render(node) {
        if (!candidate(node)) return;
        const isBlock=["NodeAudio","NodeVideo"].includes(node.Type);
        const holder=span(isBlock?"mediaUnit mediaBlock":"mediaUnit");
        holder.contentEditable="false";
        if (isBlock && node.ID) holder.dataset.block=node.ID;
        const title=node.TextMarkTextContent || node.Children?.find(c=>c.Type==="NodeLinkText")?.Data;
        const opener=button(isBlock?(node.Type==="NodeVideo"?"▷ 打开视频":"▷ 打开音频"):title||"▷ 打开媒体");
        opener.className="mediaOpen";
        opener.setAttribute("aria-expanded","false");
        const body=span("mediaBody");
        opener.onclick=()=>open(node,opener,body);
        holder.append(opener,body);
        return holder;
    }
    return {reset,render,bind(root){reset();doc=root;key=identity();}};
}
