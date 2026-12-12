import {openMerge} from "./snapshot-merge.js";
// No persisted settings. Status never contains keys, passwords or account IDs.
const phases = {
    stopped: "未启动", preparing: "正在核对远端，并在本机准备加密快照…",
    review: "请核对备份范围和发布影响", starting: "正在启用…",
    waiting: "自动备份运行中", checking: "正在检查变更…",
    pausing: "正在暂停…", paused: "已暂停，凭据仍在内存中",
    stopping: "正在停止并清理…", blocked: "已中止，凭据已释放"
};
let monitor = 0;
function badge(phase) {
    const button = document.getElementById("repository");
    if (!button) return;
    const active = phase !== "stopped";
    button.textContent = !active ? "加密仓库" : phase === "blocked" ? "备份中止" :
        phase === "paused" ? "备份暂停" : "加密仓库 · 备份";
    button.title = active ? phases[phase] + "。打开「自动备份」查看和管理。" : "";
}
function monitorClosed(api, phase) {
    clearTimeout(monitor);
    badge(phase);
    if (phase === "stopped" || phase === "blocked") return;
    monitor = setTimeout(async () => {
        try {
            const s = await api("auto_backup", {request:{kind:"status"}});
            if (!document.querySelector("#autoDialog[open]")) monitorClosed(api, s.phase);
        } catch { /* Exiting. The Rust worker is stopped on exit. */ }
    }, 8000);
}
export function openAutomaticBackup(api, book, bookName, updates) {
    if (document.querySelector("#autoDialog[open]")) return;
    clearTimeout(monitor);
    const dialog = document.createElement("dialog");
    dialog.id = "autoDialog";
    dialog.setAttribute("aria-labelledby", "autoTitle");
    dialog.innerHTML = `
    <div class="row"><h3 id="autoTitle">本次会话自动备份</h3><button id="autoClose">关闭</button></div>
    <p class="autoNotice">仅把本机已保存的数据加密后发布到可信服务。不会自动拉取、合并或覆盖本地笔记。退出当前工作空间进程后需重新启用。</p>
    <p role="status" id="autoStatus"></p><p role="alert" id="autoError"></p>
    <div id="autoReview" hidden></div>
    <div id="autoAccept" hidden>
       <p>确认后，若内容不同，快照会立即成为远端最新版本。此后自动发布新增和修改，包括新文档与附件。检测到移除、移动、范围变化、新的依赖风险或远端版本变化时中止。</p>
       <p>快照索引未加密。暂停会保留凭据，停止或退出后释放。已启用的任务会在本地保留最近的加密基线用于手动合并。预览有效期为 5 分钟。</p>
       <label><input type="checkbox" id="autoConsent">我已核对工作空间、服务、版本和文件变化，同意本次会话自动发布</label>
    </div>
    <div class="row" id="autoControls" hidden>
       <button id="autoStop">停止并释放凭据</button>
       <button id="autoPause">暂停</button><button id="autoResume">恢复并检查</button>
       <button id="autoCheck">立即检查</button><button id="autoConfirm">启用自动备份</button>
    </div>
    <div id="autoForm" hidden>
       <p id="autoScope"></p>
       <label>目标服务<select id="autoProvider"><option value="webdav">WebDAV</option><option value="s3">S3</option></select></label>
       <label>检查间隔<select id="autoInterval"><option>1</option><option>5</option><option selected>15</option><option>30</option><option>60</option></select> 分钟</label>
       <div id="autoFields"></div>
       <p class="autoNotice" id="autoNotice"></p>
       <button id="autoAgree" hidden>首次使用 · 核对内容一致并保存加密基线</button>
       <button id="autoPreview">检查远端并预览，暂不发布</button>
    </div>`;
    const get = name => dialog.querySelector("#auto" + name);
    const val = name => get(name)?.value || "";
    let state = null, timer = 0, busy = false, checking = false, closing = false;
    if (updates) {
        get("Title").textContent = "检查远端更新";
        get("Agree").hidden = false;
        get("Agree").disabled = !book;
        dialog.querySelector(".autoNotice").textContent = "请先停止自动备份。使用上次确认一致的加密基线核对本地与远端，预览后再决定是否写入当前导入副本。此流程不会修改远端或导入来源。";
        get("Preview").textContent = "检查远端并对照差异";
        get("Interval").parentElement.hidden = true;
    }
    function clear() {
        for (const input of dialog.querySelectorAll("input[type=password]")) input.value = "";
    }
    function fields() {
        clear();
        get("Fields").replaceChildren();
        function field(id, caption, placeholder = "", secret = false) {
            const label = document.createElement("label");
            label.textContent = caption;
            const node = document.createElement("input");
            node.id = "auto" + id;
            node.type = secret ? "password" : "text";
            node.autocomplete = "off";
            node.spellcheck = false;
            node.placeholder = placeholder;
            node.maxLength = secret ? 8192 : 4096;
            node.setAttribute("autocapitalize", "off");
            node.setAttribute("autocorrect", "off");
            label.append(node);
            get("Fields").append(label);
        }
        const s3 = val("Provider") === "s3";
        field("Endpoint", s3 ? "S3 服务端点" : "WebDAV 根地址", "https://…");
        if (s3) {
            field("Region", "区域", "如 us-east-1");
            field("Bucket", "专用桶名称");
            const style = document.createElement("label");
            style.innerHTML = '访问方式<select id="autoStyle"><option value="path">路径式</option><option value="virtual">虚拟主机式</option></select>';
            get("Fields").append(style);
            field("AccessKey", "访问密钥 ID", "", true);
            field("Password", "签名密钥", "", true);
            field("SessionToken", "临时会话令牌（可选）", "", true);
        } else {
            field("Directory", "相对同步目录", "如 notes");
            field("Username", "用户名", "", true);
            field("Password", "WebDAV 专用密码", "", true);
        }
        if (updates) field("Base", "加密基线目录（上次备份停止或写回后保留的 repo 路径）", "绝对路径，需包含同级的加密凭据");
        else field("Expected", "上次下载或发布的版本号", "仅空仓库可留空");
        field("Key", "仓库口令或密钥", "", true);
        field("Repeat", "再次输入仓库口令或密钥", "", true);
        get("Notice").textContent = (s3 ? "将向服务发送签名请求和临时令牌。使用桶内的 repo/。" :
            "将向服务发送用户名和专用密码。使用同步目录下的 siyuan/repo/。") +
            "预览会下载并校验最新快照，仓库口令只在本机使用。请自行保管密钥。";
    }
    get("Provider").onchange = fields;
    get("Scope").textContent = book ? "选择了「" + bookName +
        "」。将备份该导入工作空间的全部笔记本，包括已关闭的本。独立笔记本只包含自身。均不含回收站和历史版本。" :
        "请先在主窗口选择一个笔记本，以确定备份范围。";
    if (updates && book) get("Scope").textContent = "「" + bookName + "」所在的已导入工作空间。支持文档修改、新增、同本移动与移入回收站。移动和回收需逐项确认，其他变化可另存加密副本。";
    get("Preview").disabled = !book;
    fields();
    function summary(s) {
        const area = get("Review");
        area.replaceChildren();
        function line(text) {
            const p = document.createElement("p");
            p.textContent = text;
            area.append(p);
        }
        line("工作空间「" + s.space + "」 · " + s.space_id + " · 每 " + s.interval + " 分钟检查");
        line("目标 " + s.destination);
        if (s.token) {
            line("远端快照 " + (s.latest || "空仓库"));
            line("上次核对的版本号 " + s.token);
        }
        const c = s.contents;
        if (c) {
            for (const b of c.books) line("「" + b.name + "」" + (b.closed ? "（已关闭）" : "") + " · " + b.folder);
            line(c.files + " 个文件 · " + c.bytes + " 字节，含 " + c.documents + " 篇文档、" +
                c.assets + " 个附件、" + c.views + " 个数据库文件");
            const problems = c.unresolved || c.unscanned;
            line("扫描 " + c.dependencies + " 项依赖 · " + c.unresolved + " 项未解析 · " +
                c.unscanned + " 个文件未扫描" + (problems ? "。还原后部分内容可能不可用，请先核实。" : ""));
            if (s.phase === "review") {
                if (c.changes.length) {
                    line("新快照 " + c.snapshot);
                    line("新增 " + c.additions + " · 修改 " + c.modified + " · 移除 " + c.removed +
                        (c.removed ? "。移除的文件将不在最新快照中。" : ""));
                    const changes = document.createElement("pre");
                    const names = {add:"新增", modify:"修改", remove:"移除"};
                    changes.textContent = c.changes.map(item => names[item.kind] + "  " + JSON.stringify(item.path)).join("\n");
                    area.append(changes);
                } else line("与远端相同，本次不会新建版本。");
            }
        }
        if (s.checked_at) line("最近检查 " + new Date(s.checked_at * 1000).toLocaleString() + " · 已检查 " + s.checks + " 次");
        if (s.published_at) line("已发布 " + s.publications + " 次，最近 " +
            new Date(s.published_at * 1000).toLocaleString() + " · 上传 " + s.uploaded + " 个对象，复用 " + s.reused + " 个");
        if (s.base) line("保留的加密基线 " + s.base);
        if (s.local) line("保留的本地加密候选 " + s.local);
        if (s.phase === "blocked") line("请核实远端版本。若发生冲突，先下载远端到新目录，在「合并快照」核对基线、本地和远端，再手动发布。");
        if (["waiting","checking","paused","starting"].includes(s.phase))
            line("关闭此窗口后任务仍在。停止不会撤销已提交的发布，当前网络请求和锁清理可能需要一些时间。");
    }
    function render(s) {
        const p = s.phase;
        const review = p === "review";
        const same = review && s.confirmation === state?.confirmation;
        state = s;
        badge(p);
        dialog.dataset.phase = p;
        get("Status").textContent = updates && p === "stopped" ? "" : phases[p];
        if (updates && p === "stopped" && s.book === book && s.base && !val("Base")) get("Base").value = s.base;
        get("Error").textContent = s.message;
        get("Form").hidden = !["stopped","blocked"].includes(p);
        get("Review").hidden = !s.destination || p === "preparing";
        if (!same && !get("Review").hidden) summary(s);
        if (!same) get("Consent").checked = false;
        get("Accept").hidden = !review;
        get("Controls").hidden = get("Form").hidden === false || p === "stopping";
        get("Stop").textContent = ["review","preparing"].includes(p) ? "取消预览" : "停止并释放凭据";
        get("Confirm").hidden = !review;
        get("Confirm").disabled = !get("Consent").checked;
        get("Pause").hidden = !["waiting","checking"].includes(p);
        get("Resume").hidden = p !== "paused";
        get("Check").hidden = p !== "waiting";
    }
    function schedule() {
        if (["stopped","blocked"].includes(state?.phase) || !dialog.open) return;
        const ms = ["paused","review","waiting"].includes(state?.phase) ? 5000 : 400;
        timer = setTimeout(() => send({kind:"status"}), ms);
    }
    async function send(request) {
        if (busy || !dialog.open) return;
        clearTimeout(timer);
        busy = true;
        try {
            const response = api("auto_backup", {request});
            if (request.kind === "preview") clear();
            request = null;
            render(await response);
        } catch {
            get("Error").textContent = "无法执行，请核对地址、凭据、版本号与任务状态。";
        } finally {
            busy = false;
            schedule();
        }
    }
    const control = (action, extra) => send({kind:"control", control:{action, ...extra}});
    get("Consent").onchange = () => get("Confirm").disabled = !get("Consent").checked;
    get("Confirm").onclick = () => {
        if (get("Consent").checked && state?.confirmation)
            control("confirm", {confirmation:state.confirmation});
    };
    for (const id of ["Stop","Check","Pause","Resume"]) get(id).onclick = () => control(id.toLowerCase());
    const update = request => api("check_updates", {request});
    async function checkRemote(request) {
        checking = busy = true;
        get("Form").inert = true;
        get("Close").textContent = "取消检查";
        get("Error").textContent = "";
        get("Status").textContent = "正在校验基线并读取远端快照…";
        try {
            const response = update(request);
            request = null;
            clear();
            const review = await response;
            if (closing || !dialog.open) return;
            if (review.path) {
                get("Base").value = review.path;
                get("Status").textContent = "核对一致，已保存加密基线 " + review.path + " · " + review.destination + " · 快照 " + review.latest + "。请记录路径，供后续使用。";
                return;
            }
            dialog.close();
            openMerge(api, {review, ...updates});
        } catch (err) {
            get("Status").textContent = "";
            get("Error").textContent = String(err.message || err);
        } finally {
            clear();
            get("Close").textContent = "关闭";
            get("Form").inert = false;
            checking = busy = false;
        }
    }
    function requestBackup(agree) {
        if (busy || closing) return;
        if (updates && ((!agree && !val("Base").startsWith("/")) || !updates.ready())) {
            get("Error").textContent = "请保存当前草稿，并提供已验证的本地基线绝对路径。";
            return;
        }
        if (!val("Key") || val("Key") !== val("Repeat")) {
            get("Error").textContent = "两次仓库口令或密钥必须一致，且不能为空。";
            return;
        }
        const site = {provider:val("Provider"), endpoint:val("Endpoint").trim()};
        if (site.provider === "s3") Object.assign(site, {region:val("Region").trim(),bucket:val("Bucket").trim(),
            path_style:val("Style") === "path",access_key:val("AccessKey"),secret_key:val("Password"),session_token:val("SessionToken") || null});
        else Object.assign(site, {directory:val("Directory"),username:val("Username"),password:val("Password")});
        if (updates && agree) return checkRemote({kind:"agree",site,key:val("Key"),book});
        if (updates) return checkRemote({kind:"review",site,key:val("Key"),book,base:val("Base")});
        send({kind:"preview",site, key:val("Key"),expected:val("Expected").trim() || "empty", book, minutes:Number(val("Interval"))});
    }
    get("Preview").onclick = () => requestBackup(false);
    get("Agree").onclick = () => requestBackup(true);
    async function close() {
        if (closing) return;
        if (checking) {
            closing = true;
            get("Status").textContent = "正在取消检查…";
            try { await update({kind:"close"}); } finally { dialog.close(); }
            return;
        }
        if (busy) return;
        if (["preparing","review"].includes(state?.phase)) await control("stop");
        if (["preparing","review"].includes(state?.phase)) return;
        dialog.close();
    }
    dialog.oncancel = event => {event.preventDefault(); close();};
    get("Close").onclick = close;
    dialog.onclose = () => {
        clearTimeout(timer);
        clear();
        dialog.remove();
        monitorClosed(api, state?.phase || "stopped");
    };
    document.body.append(dialog);
    dialog.showModal();
    send({kind:"status"});
}
