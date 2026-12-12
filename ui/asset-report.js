import {organizer} from "./asset-organize.js";
const states={referenced:"确定引用", uncertain:"无法确定", unused:"未发现引用", missing:"缺失位置", retained:"历史保留", archived:"附件回收站"};
function element(tag,text) {
    const el=document.createElement(tag);
    if (text) el.textContent=text;
    return el;
}
export async function assetReport(api,book,jump,refresh) {
    if (document.getElementById("assetReport")) return;
    const dialog=element("dialog");
    dialog.id="assetReport";
    dialog.setAttribute("aria-labelledby","assetReportTitle");
    dialog.innerHTML=`
        <div class="row">
            <h3 id="assetReportTitle">检查附件引用</h3>
            <button id="assetReload">刷新</button><button id="assetReportClose">关闭</button>
        </div>
        <p id="assetReportStatus" role="status"></p>
        <div id="assetBrowse" hidden>
            <p>检查工作空间副本中的文档、回收站和本地历史。切换到「缺失位置」可跳到引用块，在「未发现引用」里可选择公共附件移入回收站。外部文件和插件仍可能使用它们。</p>
            <div class="row">
                <select id="assetStatus" aria-label="引用情况"></select>
                <input type="search" id="assetQuery" placeholder="按文件路径筛选" aria-label="按文件路径筛选">
            </div>
            <div class="row">
                <small id="assetCount"></small>
                <button id="assetDuplicates">查找重复</button>
                <button id="assetSelectPage" hidden>选择已显示项</button>
                <button id="assetReview" hidden></button>
            </div>
            <div id="assetMatches"></div><button id="assetMore">显示更多</button>
        </div>
        <div id="assetDecision" hidden>
            <h4 id="assetQuestion"></h4>
            <p id="assetImpact"></p>
            <ol id="assetSelected"></ol>
            <div class="row"><button id="assetCancel">返回</button><button id="assetConfirm"></button></div>
        </div>`;
    const $=id=>dialog.querySelector("#asset"+id);
    const list=$("Matches"),filter=$("Status"),query=$("Query"),info=$("ReportStatus");
    let assets=[],matches=[],limit=0,busy=false,changed=false,jumped=false,pending;
    const selected=new Map();
    const operations=organizer({dialog,api,book,loading,applied:async()=>{
        changed=true;
        query.value=filter.value="";
        await load("已更新引用，旧文件可在「历史保留」查看。");
    }});
    function choose() {
        const restore=filter.value==="archived";
        $("Review").textContent=(restore?"恢复":"移入回收站")+" · "+selected.size;
        $("Review").disabled=!selected.size;
        $("Review").hidden=$("SelectPage").hidden=!restore && filter.value!=="unused";
        $("SelectPage").disabled=!list.querySelector("input");
        $("SelectPage").textContent=list.querySelector("input:not(:checked)")?"选择已显示项":"取消选择";
    }
    function draw() {
        const shown=matches.slice(limit,limit+80);
        for (const asset of shown) {
            const entry=element("div");
            entry.dataset.status=asset.status;
            entry.dataset.path=asset.path;
            const label=element("label");
            if (asset.token && filter.value===asset.status) {
                const box=element("input");
                box.type="checkbox";
                box.dataset.index=String(list.children.length);
                box.onchange=()=>{
                    if (box.checked && selected.size>=500) {
                        box.checked=false;
                        info.textContent="每次最多选择 500 项";
                    } else if (box.checked) selected.set(asset.id,asset);
                    else selected.delete(asset.id);
                    choose();
                };
                label.append(box);
            }
            label.append(element("bdi",asset.path));
            const text=asset.status==="missing" ? "当前副本缺少附件 · 文档 #"+asset.note+
                (asset.block?" · 块 "+asset.block:"") : states[asset.status]+" · "+asset.bytes.toLocaleString()+" B · "+asset.reason;
            entry.append(label,element("small",text));
            if (asset.note) {
                const button=element("button",asset.block?"定位引用块":"打开相关文档");
                if (asset.block) button.dataset.block=asset.block;
                button.onclick=()=>{ jumped=true; dialog.close(); jump(asset.note,asset.block); };
                entry.append(button);
            }
            if (["referenced","uncertain"].includes(asset.status)) entry.append(operations.rename(asset));
            list.append(entry);
        }
        limit+=shown.length;
        $("More").hidden=limit>=matches.length;
        $("Count").textContent="显示 "+limit+" / "+matches.length+" 项";
        choose();
    }
    function search() {
        const text=query.value.trim().toLowerCase();
        matches=assets.filter(a=>(filter.value?a.status===filter.value:!["archived","retained"].includes(a.status)) && a.path.toLowerCase().includes(text));
        selected.clear();
        list.replaceChildren();
        limit=list.scrollTop=0;
        draw();
    }
    function loading(active) {
        dialog.inert=busy=active;
        dialog.setAttribute("aria-busy",String(active));
    }
    function back() {
        pending=null;
        $("Decision").hidden=true;
        $("Browse").hidden=false;
        $("Reload").disabled=false;
        $("Selected").replaceChildren();
    }
    async function load(message="") {
        if (busy || !dialog.open) return;
        loading(true);
        back();
        $("Browse").hidden=true;
        info.textContent="正在分析本地副本…";
        try {
            const data=await api("asset_report",{book});
            if (!dialog.open) return;
            assets=data.files.concat(data.missing.map(row=>({...row,status:"missing"})));
            const previous=filter.value;
            filter.replaceChildren(new Option("全部附件与缺失 · "+assets.filter(a=>!["archived","retained"].includes(a.status)).length,""));
            for (const [status,label] of Object.entries(states)) {
                filter.add(new Option(label+" · "+assets.filter(a=>a.status===status).length,status));
            }
            filter.value=previous;
            search();
            $("Browse").hidden=false;
            info.textContent=message+(data.incomplete?" 扫描不完整，禁止清理。"+data.incomplete:"");
        } catch (e) {
            info.textContent=message+" 清单读取失败，请刷新。"+String(e);
        } finally { loading(false); }
    }
    $("SelectPage").onclick=()=>{
        const all=!list.querySelector("input:not(:checked)");
        for (const box of list.querySelectorAll("input")) {
            const asset=matches[Number(box.dataset.index)];
            if (all) selected.delete(asset.id);
            else if (selected.size<500) selected.set(asset.id,asset);
            box.checked=selected.has(asset.id);
        }
        choose();
    };
    $("Review").onclick=()=>{
        if (!selected.size || busy) return;
        const files=[...selected.values()];
        const restore=filter.value==="archived";
        pending={book,restore,items:files.map(({id,token})=>({id,token}))};
        $("Browse").hidden=true;
        $("Reload").disabled=true;
        $("Question").textContent=(restore?"恢复":"移入附件回收站")+" "+files.length+" 项 · "+
            files.reduce((n,f)=>n+f.bytes,0).toLocaleString()+" B";
        $("Selected").replaceChildren(...files.map(f=>element("li",f.path)));
        $("Impact").textContent=(restore?"恢复到原路径，已有引用将重新生效。":
            "同一工作空间的所有笔记本将不再显示或导出这些文件。可在「附件回收站」恢复。原始字节仍会保留，不能释放磁盘空间。")+
            "源文件和原始快照保持不变。";
        $("Confirm").textContent=restore?"确认恢复":"确认移入回收站";
        $("Decision").hidden=false;
        $("Cancel").focus();
    };
    $("Confirm").onclick=async()=>{
        if (!pending || busy) return;
        const request=pending;
        pending=null;
        loading(true);
        info.textContent="正在重新核对引用…";
        let message;
        try {
            await api("change_assets",request);
            changed=true;
            message=(request.restore?"已恢复 ":"已移入附件回收站 ")+request.items.length+" 项。";
        } catch (e) {
            message="操作失败，请重新核对。"+String(e);
        } finally { loading(false); }
        await load(message);
    };
    $("Cancel").onclick=back;
    $("ReportClose").onclick=()=>{if (!busy) dialog.close();};
    $("Reload").onclick=()=>load();
    $("More").onclick=draw;
    filter.onchange=query.oninput=search;
    dialog.oncancel=e=>{
        if (busy || pending || operations.cancel()) e.preventDefault();
        if (!busy && pending) back();
    };
    dialog.onclose=()=>{
        dialog.remove();
        if (changed && !jumped) refresh();
    };
    document.body.append(dialog);
    dialog.showModal();
    await load();
}
