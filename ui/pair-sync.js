// A timer can only request a probe. Writes need both the live Rust grant and
// an editor queue turn in which the single main window has no unsaved draft.
import {serviceFields,selectedSite} from "./service-fields.js";
import {openAutomaticBackup} from "./automatic-backup.js";

const phases = {
    stopped:"未运行", preparing:"正在验证两端全部文件…", review:"内容一致，等待双向授权",
    waiting:"本次会话正在同步", checking:"正在检查两端版本…", pending:"等待本机空闲",
    applying:"正在核对变更并同步…", stopping:"正在停止并清理…", blocked:"同步已中止"
};
const labels = {start:"启用时的基线",pull:"接收远端变更",publish:"发布本地变更"};

export function pairedSync(api,{queue,notify,clean,changed}) {
    let timer, dialog, state, busy=false, active=null, book, bookName, canceled=false;
    const get = key => dialog.querySelector("#pair"+key);
    const val = key => get(key)?.value || "";
    const invoke = (kind,fields={}) => api("check_updates",{request:{kind:"pair",request:{kind,...fields}}});
    const other = () => !!document.querySelector("dialog[open]:not(#pairDialog):not(#pairBusy)");
    const badge = document.createElement("button");
    badge.id = "pairBadge";
    badge.hidden = true;
    document.getElementById("status").after(badge);
    badge.onclick = () => {if (!dialog && !other() && !busy) open(book,bookName);};
    function clear() {
        if (dialog) for (const input of dialog.querySelectorAll('input[type=password]')) input.value="";
    }
    function fields() {
        clear();
        get("Fields").replaceChildren();
        const {field,s3}=serviceFields("pair",get,val);
        field("Key","仓库口令或密钥","",true);
        field("Repeat","再次输入仓库口令或密钥","",true);
        get("SiteNotice").textContent = (s3 ? "将向服务发送签名请求和临时令牌。使用桶内的 repo/。" :
            "将向服务发送用户名和专用密码。使用同步目录下的 siyuan/repo/。") + " 仓库口令只在本机使用。";
    }
    function paths(target,record) {
        const label = document.createElement("p");
        label.textContent = new Date(record.at).toLocaleString() + " · " + labels[record.kind] +
            (record.completed?" · 完成":" · 结果待核对，请先手动检查两端");
        target.append(label);
        const list = record.kind === "start" ? [["初始加密基线",record.local]] :
            [["上次共同基线",record.previous],
             [record.kind==="pull"?"写回前本地恢复点":"本地加密候选",record.local]];
        if (record.kind === "pull") list.push(["下载的加密仓库",record.next]);
        for (const [text,path] of list) {
            const row=document.createElement("label");
            row.textContent=text;
            const input=document.createElement("input");
            input.readOnly=true;
            input.value=path;
            input.onclick=()=>input.select();
            row.append(input);
            target.append(row);
        }
    }
    function render(next) {
        state=next;
        const p=state.phase, review=p==="review", stopped=p==="stopped" || p==="blocked";
        if (stopped) active=null;
        badge.hidden=stopped && p!=="blocked" || review;
        badge.textContent=p==="blocked"?"双向同步中止":p==="waiting"?"双向同步中":"正在同步…";
        badge.title=phases[p]+"。打开双向同步管理。";
        if (!dialog) return;
        dialog.dataset.phase=p;
        // Stopping after an undo is a successful state. Reserve the alert
        // for failed operations and blocked sessions, including network errors.
        const problem = p==="blocked";
        get("Status").textContent=phases[p]+(!problem && state.message ? " · "+state.message : "");
        get("Error").textContent=problem ? state.message || phases[p] : "";
        get("Form").hidden=!stopped;
        get("Grant").hidden=!review;
        get("Details").hidden=!state.destination;
        get("Stop").hidden=stopped||p==="stopping";
        get("Check").hidden=p!=="waiting";
        get("Manual").hidden=!stopped||!state.base||state.book!==book;
        get("Undo").hidden=!state.undo;
        get("UndoTrust").checked=false;
        get("UndoApply").disabled=true;
        get("Details").replaceChildren();
        if (state.destination) {
            const lines=[
                "工作空间「"+state.space+"」 · "+state.space_id+" · 每 "+state.interval+" 分钟检查",
                state.destination, ...state.books.map(b=>"「"+b.name+"」 "+b.folder),
                "启用时 "+state.documents+" 篇文档 · "+state.files+" 个文件 · "+state.bytes+" 字节",
                "最近确认的快照 "+state.latest, "版本号 "+state.version,
                "已检查 "+state.checks+" 次 · 接收 "+state.downloads+" 批 · 发布 "+state.uploads+" 批"
            ];
            if (state.outgoing) lines.push("保留的本地变更会在下一轮重新核对后发布。");
            if (state.base) lines.push("最近确认的基线 "+state.base);
            if (state.changes.length) lines.push("最近处理的文档",...state.changes);
            const summary=document.createElement("pre");
            summary.textContent=lines.join("\n");
            get("Details").append(summary);
            if (state.recovery) paths(get("Details"),state.recovery);
        }
        get("Inbound").checked=get("Outbound").checked=false;
        get("Confirm").disabled=true;
    }
    function schedule(delay) {
        clearTimeout(timer);
        if (state?.phase==="waiting" && active===state.session)
            timer=setTimeout(()=>cycle(false),delay??state.interval*60000);
    }
    async function stop() {
        canceled=true;
        clearTimeout(timer);
        active=null;
        let result=await invoke("status");
        if (result.session && !["stopped","blocked"].includes(result.phase))
            result=await invoke("stop",{session:result.session});
        render(result);
        if (result.phase==="stopping" && !busy)
            timer=setTimeout(()=>stop().catch(()=>notify("请重新打开双向同步核对状态。")),350);
    }
    async function run(task) {
        if (busy) return;
        clearTimeout(timer);
        busy=true;
        canceled=false;
        if (dialog) {
            get("Form").inert=get("Grant").inert=get("Undo").inert=true;
            get("Error").textContent="";
            get("Check").disabled=true;
            get("Stop").hidden=false;
        }
        try {await task();}
        catch (err) {
            const reason=String(err.message||err);
            try {await stop();} catch {active=null;}
            const message=state?.phase==="blocked" && state.message ? state.message : reason;
            if (dialog) get("Error").textContent=message;
            notify("双向同步停止 · "+message);
        } finally {
            busy=false;
            if (dialog) {
                get("Form").inert=get("Grant").inert=get("Undo").inert=false;
                get("Check").disabled=false;
            }
            if (state?.phase==="stopping") await stop();
            else schedule();
        }
    }
    // Freeze input only for a confirmed operation. The inexpensive probe
    // above can run while another interaction starts. Recheck after the queue.
    async function exclusive(task) {
        let error;
        await queue(async()=>{
            let progress;
            try {
                if (canceled || !clean() || other()) throw Error("存在未保存的草稿或其他窗口，请保存后重新启用。");
                if (!dialog) {
                    progress=document.createElement("dialog");
                    progress.id="pairBusy";
                    progress.innerHTML='<p>正在验证两端变更，完成后可继续编辑。</p><button>取消并停止同步</button>';
                    progress.querySelector("button").onclick=()=>stop();
                    progress.oncancel=event=>{event.preventDefault();stop();};
                    document.body.append(progress);
                    progress.showModal();
                }
                await task();
            } catch (err) {error=err;}
            finally {if(progress){progress.close();progress.remove();}}
        });
        if (error) throw error;
    }
    async function cycle(manual) {
        if (!active || active!==state?.session || busy) return;
        if (!manual && other()) {schedule(5000);return;}
        await run(async()=>{
            if (!clean() || other()) throw Error("有未保存的草稿，请保存后重新启用。");
            if (dialog) get("Status").textContent=phases.checking;
            const session=active;
            const prior=state.downloads;
            const pending=await invoke("probe",{session,saved:true});
            if (canceled) return;
            render(pending);
            if (pending.phase!=="pending") return;
            await exclusive(async()=>{
                if (dialog) get("Status").textContent=phases.applying;
                let result;
                try {result=await invoke("step",{session,request:pending.request,saved:true});}
                catch (err) {
                    // An acknowledged cancellation can race with COMMIT. Never
                    // leave an editor bound to the obsolete revision.
                    const info=await invoke("status");
                    if (info.session===session && info.downloads>prior && clean()) await changed(info.applied);
                    throw err;
                }
                render(result);
                if (result.downloads>prior) await changed(result.applied);
                notify(result.downloads>prior?"已接收远端文档，可在双向同步中撤销。":"已完成本轮同步。");
            });
        });
    }
    function open(selected,name) {
        if (dialog || busy) return;
        if (!active){book=selected;bookName=name;}
        dialog=document.createElement("dialog");
        dialog.id="pairDialog";
        dialog.setAttribute("aria-labelledby","pairTitle");
        dialog.innerHTML=`
          <div class="row"><h3 id="pairTitle">本次会话双向自动同步</h3><button id="pairClose">关闭</button></div>
          <p id="pairStatus" role="status">正在读取状态…</p><p id="pairError" role="alert"></p>
          <section id="pairForm" hidden>
            <p id="pairScope"></p>
            <p>请先停止单向备份。需要两端内容完全相同，所有笔记本均已打开。若存在差异，先用「检查远端更新」手动核对。只使用可信的专用服务。</p>
            <label>目标服务<select id="pairProvider"><option value="webdav">WebDAV</option><option value="s3">S3</option></select></label>
            <label>检查间隔<select id="pairInterval"><option>1</option><option selected>5</option><option>15</option></select> 分钟</label>
            <div id="pairFields"></div><p id="pairSiteNotice"></p>
            <button id="pairPreview">下载并核对全部内容</button>
          </section>
          <section id="pairDetails" hidden></section>
          <section id="pairGrant" hidden>
            <p>两端内容一致。以下授权覆盖上面列出的所有笔记本，仅限新增的普通文档及纯文本段落正文的修改。定时检查会持续到停止、超时或退出。变更时会短暂暂停编辑。</p>
            <p>出现冲突、移动、回收、附件或不支持的变化会停止同步。服务可见快照索引元数据。密钥不会写入应用配置。加密恢复点会保留在本机。</p>
            <label><input type="checkbox" id="pairInbound">我同意自动接收远端更改，写入当前本地导入副本</label>
            <label><input type="checkbox" id="pairOutbound">我同意将范围内已保存的新文档和正文修改加密并自动发布至上述服务</label>
            <button id="pairConfirm" disabled>启用双向自动同步</button>
          </section>
          <div class="row"><button id="pairCheck" hidden>立即同步</button><button id="pairStop" hidden>停止并释放凭据</button><button id="pairManual" hidden>手动核对差异</button></div>
          <section id="pairUndo" hidden>
            <p>停止自动同步，恢复最近一批远端修改前的正文，并把该批新文档移入本机回收站。不会回退服务上的版本。若已继续编辑，请使用加密恢复点。</p>
            <label><input type="checkbox" id="pairUndoTrust">我确认停止并撤销最近一批接收</label>
            <button id="pairUndoApply" disabled>撤销接收</button>
          </section>
          <details id="pairHistory"><summary>查看本机最近 32 条恢复记录</summary>
            <p>可在「加密仓库」将恢复点恢复到新目录。断网、取消或意外退出后请先检查操作结果。记录仅用于定位，不会据此自动联网。</p>
            <div id="pairRecords"></div>
          </details>`;
        get("Scope").textContent=book?"「"+bookName+"」所在的整个导入工作空间。":"请先在主窗口选择导入的笔记本。";
        get("Provider").onchange=fields;
        get("Preview").disabled=!book;
        fields();
        get("Preview").onclick=()=>run(async()=>{
            if (!clean()) throw Error("请先保存草稿。");
            if (!val("Key") || val("Key")!==val("Repeat")) throw Error("两次仓库口令或密钥必须相同，且不能为空。");
            get("Status").textContent=phases.preparing;
            const pending=invoke("preview",{site:selectedSite(val),key:val("Key"),book,minutes:Number(val("Interval")),saved:true});
            clear();
            const result=await pending;
            if (canceled) await stop();
            else render(result);
        });
        get("Inbound").onchange=get("Outbound").onchange=()=>{
            get("Confirm").disabled=!get("Inbound").checked||!get("Outbound").checked;
        };
        get("Confirm").onclick=()=>run(async()=>{
            if (get("Confirm").disabled||!clean()) throw Error("请先保存草稿并确认两项授权。");
            get("Status").textContent=phases.checking;
            const result=await invoke("confirm",{session:state.session,confirmation:state.confirmation,saved:true,
                inbound:get("Inbound").checked,outbound:get("Outbound").checked});
            if (canceled) return stop();
            render(result);
            active=result.session;
        });
        get("Check").onclick=()=>cycle(true);
        get("Stop").onclick=()=>stop();
        get("Manual").onclick=()=>{
            if (busy) return;
            const base=state.base;
            dialog.close();
            openAutomaticBackup(api,book,bookName,{ready:clean,base,changed:()=>queue(()=>changed(null))});
        };
        get("UndoTrust").onchange=()=>get("UndoApply").disabled=!get("UndoTrust").checked;
        get("UndoApply").onclick=()=>run(()=>exclusive(async()=>{
            if (!get("UndoTrust").checked) throw Error("请先核对撤销范围。");
            const result=await invoke("undo",{session:state.session,token:state.undo,saved:true});
            render(result);
            await changed(result.applied);
        }));
        get("History").ontoggle=async()=>{
            if (!dialog || !get("History").open) return;
            const target=get("Records");
            target.textContent="正在核对恢复记录…";
            try {
                const rows=await invoke("history");
                target.textContent=rows.length?"":"暂无记录";
                for (const r of rows) paths(target,r);
            } catch {target.textContent="无法读取恢复记录。";}
        };
        async function close() {
            if (busy) return;
            if (state?.phase==="review") await stop();
            dialog.close();
        }
        dialog.oncancel=event=>{event.preventDefault();close();};
        get("Close").onclick=close;
        dialog.onclose=()=>{
            clear();
            dialog.remove();
            dialog=null;
        };
        document.body.append(dialog);
        dialog.showModal();
        run(async()=>{
            const info=await invoke("status");
            if (["waiting","pending","checking"].includes(info.phase) && active!==info.session) return stop();
            render(info);
        });
    }
    window.addEventListener("pagehide",()=>{ if(active) invoke("stop",{session:active}).catch(()=>{}); });
    return open;
}
