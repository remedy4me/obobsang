// The backend supplies every path and the exact list of impacted documents.
// Confirmation uses the original change, never the form after editing.
export function organizer({dialog,api,book,loading,applied}) {
    const $=id=>dialog.querySelector("#asset"+id);
    const section=document.createElement("section");
    section.id="assetOrganizer";
    section.hidden=true;
    section.innerHTML=`
        <h4 id="assetOperation"></h4>
        <div id="assetForm">
            <div id="assetRenameFields">
                <bdi id="assetSource"></bdi>
                <label>新名称<input id="assetStem" autocomplete="off" placeholder="名称，不含扩展名和空格"></label>
                <small>保留扩展名，自动附加新的思源文件 ID。</small>
            </div>
            <div id="assetReuseFields" hidden>
                <label>相同内容<select id="assetGroup"></select></label>
                <label>更新此文件的引用<select id="assetFrom"></select></label>
                <label>统一指向<select id="assetTo"></select></label>
                <small>仅复用相同目录、同一扩展名且字节完全相同的文件。文档附件只能在原文档内复用。</small>
            </div>
        </div>
        <div id="assetPlan" hidden>
            <div class="assetPaths"><bdi id="assetOld"></bdi> → <bdi id="assetNew"></bdi></div>
            <p id="assetSummary"></p>
            <ol id="assetImpacts"></ol>
            <p>仅更新当前副本。旧文件用于恢复历史和回收站，不释放磁盘空间。外部文件、插件和原始目录不更新。</p>
        </div>
        <div class="row">
            <button id="assetBack">返回</button>
            <button id="assetPreview">预览引用</button>
            <button id="assetApply" hidden>确认更新引用</button>
        </div>`;
    dialog.append(section);
    const status=$("ReportStatus");
    let source,groups,pending;
    function leave() {
        pending=groups=source=null;
        section.hidden=true;
        $("Reload").disabled=false;
        $("Browse").hidden=false;
        $("Impacts").replaceChildren();
        for(const name of ["Group","From","To"]) $(name).replaceChildren();
        status.textContent="";
    }
    function review(show) {
        $("Back").textContent=show?"修改选择":"返回";
        $("Plan").hidden=$("Apply").hidden=!show;
        $("Form").hidden=$("Preview").hidden=show;
        if (!show) pending=null;
    }
    function start(file) {
        source=file;
        $("Operation").textContent=file?"重命名附件":"复用重复附件";
        status.textContent="";
        $("Reload").disabled=$("Browse").hidden=true;
        section.hidden=false;
        $("ReuseFields").hidden=!!file;
        $("RenameFields").hidden=!file;
        review(false);
        if (file) {
            $("Source").textContent=file.path;
            $("Stem").value=file.path.split("/").at(-1).replace(/(-\d{14}-[a-z0-9]{7})?\.[^.]+$/i,"");
            $("Stem").select();
        }
    }
    function chooseGroup() {
        const group=groups[$("Group").selectedIndex];
        const options=()=>group.map(f=>new Option(f.path,String(f.id)));
        $("From").replaceChildren(...options());
        $("To").replaceChildren(...options());
        $("To").selectedIndex=1;
    }
    $("Group").onchange=chooseGroup;
    async function run(message,fn){
        if (dialog.inert || !dialog.open) return;
        loading(true);
        status.textContent=message;
        try {await fn();}
        catch(error){status.textContent=String(error);}
        finally {loading(false);}
    }
    $("Duplicates").onclick=()=>run("正在分组并核对相同大小的文件…",async()=>{
        groups=await api("duplicate_assets",{book});
        if (!groups.length) {
            status.textContent="32 MiB 以内的普通附件中未发现相同内容。";
            return;
        }
        start(null);
        $("Group").replaceChildren(...groups.map((g,i)=>new Option(
            (i+1)+" / "+groups.length+" · "+g.length+" 个文件 · 各 "+g[0].bytes.toLocaleString()+" B · "+g[0].path,String(i))));
        chooseGroup();
    });
    $("Preview").onclick=()=>run("正在核对所有打开的笔记本…",async()=>{
        const change=source?{kind:"rename",id:source.id,name:$("Stem").value.trim()}:
            {kind:"reuse",id:Number($("From").value),target:Number($("To").value)};
        if (change.id===change.target) throw Error("请选择两个不同的文件。");
        const {old,new:path,impacts,key,token}=await api("preview_asset_change",{book,change});
        pending={change,book,key,token};
        $("Old").textContent=old;
        $("New").textContent=path;
        $("Summary").textContent=impacts.length+" 篇文档 · "+impacts.reduce((n,d)=>n+d.links,0)+" 处引用";
        $("Impacts").replaceChildren(...impacts.map(row=>{
            const item=document.createElement("li");
            item.textContent=(row.title||"无标题")+" · #"+row.id+" · "+row.links+" 处";
            return item;
        }));
        status.textContent="";
        review(true);
        $("Back").focus();
    });
    $("Apply").onclick=async()=>{
        if (!pending || dialog.inert) return;
        let success=false;
        await run("正在复查并更新引用…",async()=>{
            await api("apply_asset_change",pending);
            leave();
            success=true;
        });
        if (success) await applied();
    };
    $("Back").onclick=()=>{if (pending) {review(false);status.textContent="";} else leave();};
    return {
        cancel(){if (section.hidden) return false; $("Back").click(); return true;},
        rename(file) {
            const button=document.createElement("button");
            button.textContent="重命名";
            button.className="assetRename";
            button.onclick=()=>start(file);
            return button;
        }
    };
}
