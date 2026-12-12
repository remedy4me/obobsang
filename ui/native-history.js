// Only the explicit Import button reads the original workspace. Searches,
// comparisons and restores operate on the pinned local snapshots.
const ops={clean:"清理",update:"更新",delete:"删除",format:"格式化",sync:"同步",replace:"替换",outline:"大纲"};
export function openNativeHistory(api,target,note,canApply,afterRestore) {
    if (document.getElementById("nativeHistoryDialog")) return;
    const book=target.id;
    const panel=document.createElement("dialog");
    panel.id="nativeHistoryDialog";
    panel.dataset.book=String(book);
    panel.setAttribute("aria-labelledby","nativeHistoryTitle");
    panel.innerHTML=`
      <div class="row"><h3 id="nativeHistoryTitle">思源文件历史</h3>
        <button id="nativeHistoryClose">关闭</button></div>
      <div id="nativeHistoryBrowse">
        <details id="nativeHistoryImportBox">
          <summary>从原工作空间导入历史</summary>
          <p>只读扫描该笔记本在 history 下的 .sy 文档。日期范围同时用于导入和查找，默认不限。不会导入附件、数据库或加密内容，也不会自动访问源目录。</p>
          <div class="row">
            <input id="nativeHistoryPath" aria-label="工作空间或 history 目录的绝对路径" placeholder="原工作空间或 history 目录的绝对路径" spellcheck="false">
            <button id="nativeHistoryImport">导入副本</button>
          </div>
        </details>
        <div id="nativeHistoryFilters">
          <input id="nativeHistoryQuery" type="search" aria-label="查找历史" placeholder="标题、正文或文档 ID">
          <select id="nativeHistoryOp" aria-label="历史操作"><option value="">所有操作</option></select>
          <label>从 <input id="nativeHistoryFrom" type="date"></label>
          <label>至 <input id="nativeHistoryTo" type="date"></label>
          <label id="nativeHistoryOnlyLabel"><input id="nativeHistoryOnly" type="checkbox"> 仅当前文档</label>
          <button id="nativeHistorySearch">查找</button>
        </div>
        <p id="nativeHistoryReport" role="status"></p>
        <div id="nativeHistoryList"></div>
        <div class="row">
          <button id="nativeHistoryPrev" disabled>上一页</button>
          <span id="nativeHistoryPage"></span>
          <button id="nativeHistoryNext" disabled>下一页</button>
        </div>
      </div>
      <div id="nativeHistoryComparison" hidden>
        <p id="nativeHistorySource"></p>
        <div id="nativeHistoryPair">
          <div><strong>当前副本</strong><p id="nativeHistoryCurrentTitle"></p>
          <textarea id="nativeHistoryCurrent" readonly aria-label="当前副本正文"></textarea></div>
          <div><strong>历史版本</strong><p id="nativeHistoryPastTitle"></p>
          <textarea id="nativeHistoryPast" readonly aria-label="历史版本正文"></textarea></div>
        </div>
        <div class="row">
          <span id="nativeHistorySummary"></span><button id="nativeHistoryDiff">定位首处差异</button>
        </div>
        <p id="nativeHistoryWarning"></p>
        <div class="row">
          <button id="nativeHistoryBack">返回列表</button>
          <button id="nativeHistoryRestore">恢复此版本…</button>
        </div>
        <div id="nativeHistoryDecision" hidden>
          <p id="nativeHistoryQuestion"></p>
          <button id="nativeHistoryCancel">取消</button>
          <button id="nativeHistoryConfirm">确认恢复到本地</button>
        </div>
      </div>
      <p id="nativeHistoryError" role="alert"></p>`;
    const $=key=>panel.querySelector("#nativeHistory"+key);
    $("Title").textContent+=" · "+target.name;
    for (const [key,label] of Object.entries(ops)) $("Op").add(new Option(label,key));
    $("OnlyLabel").hidden=!note;
    $("Only").checked=!!note;
    let busy=false, offset=0, choice, committed=false;
    function decision(asking) {
        $("Decision").hidden=!asking;
        $("Restore").hidden=asking;
        if (asking) $("Cancel").focus();
    }
    function back() {
        decision(false);
        choice=null;
        $("Comparison").hidden=true;
        $("Browse").hidden=false;
        $("Current").value=$("Past").value="";
        $("Error").textContent="";
    }
    async function perform(label,work) {
        if (busy || !panel.open || committed) return;
        busy=panel.inert=true;
        panel.setAttribute("aria-busy","true");
        $("Error").textContent=label;
        try {
            await work();
            $("Error").textContent="";
        } catch(error) {
            $("Error").textContent=String(error);
        } finally {
            panel.setAttribute("aria-busy","false");
            panel.inert=busy=false;
        }
    }
    const dates=()=>({from:$("From").value,to:$("To").value});
    function summarize(current,past) {
        const a=$("Current").value, b=$("Past").value;
        $("Diff").hidden=true;
        if (!current) return "本地没有该文档。";
        const prefix=current.title===past.title ? "标题相同" : "标题不同";
        if (a===b) return prefix+"，可见正文相同。格式或其他属性可能不同。";
        let index=0,line=1;
        while(index<a.length && index<b.length && a[index]===b[index]) {
            if (a[index++]==="\n") ++line;
        }
        if (index>0 && /[\ud800-\udbff]/.test(a[index-1])) --index;
        $("Diff").hidden=false;
        $("Diff").onclick=()=>{
            for (const area of [$("Current"),$("Past")]) {
                const text=area.value;
                const end=text.indexOf("\n",index);
                area.setSelectionRange(index,end<0?text.length:end);
                area.scrollTop=(line-1)*parseFloat(getComputedStyle(area).lineHeight);
            }
            $("Past").focus({preventScroll:true});
        };
        return prefix+"，正文首处差异在第 "+line+" 行。";
    }
    function compare(row) {
        return perform("正在读取版本…",async()=>{
            const data=await api("compare_native_history",{book,entry:row.entry});
            if (!panel.open) return;
            $("Source").textContent=row.created+" · "+ops[row.op]+" · "+row.path+" · #"+row.entry;
            $("CurrentTitle").textContent=data.current ? data.current.title||"无标题":"当前文档不存在";
            $("Current").value=data.current?.body??"";
            $("PastTitle").textContent=data.historical.title||"无标题";
            $("Past").value=data.historical.body;
            $("Summary").textContent=summarize(data.current,data.historical);
            const action=data.current?"将更新同一文档并保留其当前位置，当前版本进入本地历史。":
                "将按原文档 ID 在本笔记本根目录恢复一份独立副本。";
            $("Warning").textContent="这里只比较标题与可见正文。恢复将使用完整文档块结构，附件和数据库仍沿用本地版本。";
            $("Question").textContent=action+"不会改写源工作空间。";
            $("Restore").textContent=data.current?"恢复此版本…":"恢复缺失文档…";
            $("Restore").disabled=false;
            choice={book,entry:row.entry,token:data.token};
            decision(false);
            $("Browse").hidden=true;
            $("Comparison").hidden=false;
        });
    }
    async function search(next=0,initial=false) {
        const query={...dates(),keyword:$("Query").value,op:$("Op").value,
            note:$("Only").checked?note:null,offset:next};
        $("List").replaceChildren();
        $("Prev").disabled=$("Next").disabled=true;
        $("Page").textContent="";
        const data=await api("native_history",{book,query});
        if (!panel.open) return;
        offset=next;
        for (const row of data.items) {
            const btn=document.createElement("button");
            btn.dataset.entry=row.entry;
            btn.dataset.doc=row.doc;
            const label=document.createElement("strong");
            label.textContent=row.created+" · "+ops[row.op]+" · "+(row.title||"无标题");
            const path=document.createElement("small");
            path.textContent=row.path+" · #"+row.entry;
            btn.append(label,path);
            btn.onclick=()=>compare(row);
            $("List").append(btn);
        }
        if (!data.items.length) {
            $("List").textContent="未找到匹配的本地历史。可调整筛选条件或导入原版历史。";
            if (initial) $("ImportBox").open=true;
        }
        $("Prev").disabled=next===0;
        $("Next").disabled=!data.more;
        $("Page").textContent="第 "+(1+next/50)+" 页 · "+data.items.length+" 条";
    }
    $("Import").onclick=()=>perform("正在只读导入…",async()=>{
        const path=$("Path").value.trim();
        if (!path) throw Error("请输入原工作空间或 history 目录的绝对路径。");
        const r=await api("import_native_history",{book,path,...dates()});
        $("Report").textContent="新增 "+r.added+" 份，已有 "+r.existing+" 份，跳过不支持的文档 "+
            r.unsupported+" 份、加密批次 "+r.encrypted+" 个、其他不适用文档 "+r.excluded+" 份。";
        if (panel.open) await search();
    });
    $("Search").onclick=()=>perform("正在查找…",()=>search());
    $("Query").oninput=()=>{
        $("Prev").disabled=$("Next").disabled=true;
        $("Page").textContent="按回车或点击查找以更新结果";
    };
    $("Query").onkeydown=e=>{if (e.key==="Enter" && !e.isComposing) $("Search").click();};
    for (const key of ["Only","Op","From","To"]) $(key).onchange=()=>$("Search").click();
    $("Prev").onclick=()=>perform("正在查找…",()=>search(Math.max(0,offset-50)));
    $("Next").onclick=()=>perform("正在查找…",()=>search(offset+50));
    $("Back").onclick=back;
    $("Restore").onclick=()=>{if (choice && !busy) decision(true);};
    $("Cancel").onclick=()=>decision(false);
    $("Confirm").onclick=()=>{
        if (busy || !choice || $("Decision").hidden) return;
        perform("正在恢复副本…",async()=>{
            if (!canApply()) throw Error("请先保存当前编辑，再重新核对版本。");
            const requested=choice;
            choice=null;
            decision(false);
            $("Restore").disabled=true;
            const restored=await api("restore_native_history",requested);
            committed=true;
            panel.close();
            afterRestore(restored);
        });
    };
    panel.oncancel=event=>{
        if (busy) return event.preventDefault();
        if (!$("Decision").hidden) {event.preventDefault();decision(false);}
        else if (!$("Comparison").hidden) {event.preventDefault();back();}
    };
    $("Close").onclick=()=>{if (!busy) panel.close();};
    panel.onclose=()=>panel.remove();
    document.body.append(panel);
    panel.showModal();
    perform("正在读取已导入历史…",()=>search(0,true));
}
