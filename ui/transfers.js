// All remote actions are explicit. Only an immutable, reviewed snapshot
// can advance a remote pointer. No credentials go into persistent state.
const texts = {
    download: ["下载快照", "检查远端", "下载到新仓库"],
    upload: ["发布快照", "预览发布", "确认发布到远端"],
    encrypt: ["加密", "核对来源", "创建加密副本"],
    decrypt: ["解密", "核对来源", "创建明文副本"]
};

export function openTransfer(api, notebook, downloads, s3 = false) {
    if (document.querySelector("#transferDialog[open]")) return;
    const dialog = document.createElement("dialog");
    dialog.id = "transferDialog";
    dialog.setAttribute("aria-labelledby", "transferTitle");
    dialog.innerHTML = '<div class="row"><h3 id="transferTitle"></h3><button id="transferClose">关闭</button></div>' +
        '<div id="transferModes"></div><p id="transferNotice"></p>' +
        '<form autocomplete="off" novalidate><div id="transferFields"></div>' +
        '<p role="alert" id="transferError"></p><p role="status" id="transferStatus"></p>' +
        '<div id="transferReview" hidden></div><div class="row">' +
        '<button type="button" id="transferReset" hidden>返回修改</button><button id="transferSubmit" type="submit"></button>' +
        '</div></form><div id="transferResult" hidden></div>';
    const get = name => dialog.querySelector("#transfer" + name);
    const form = dialog.querySelector("form");
    const fields = get("Fields");
    const review = get("Review");
    const result = get("Result");
    const status = get("Status");
    const error = get("Error");
    const submit = get("Submit");
    const reset = get("Reset");
    const modes = get("Modes");
    const notify = get("Notice");
    const controls = new Map();
    get("Title").textContent = notebook ? "原版笔记本转换" : s3 ? "S3 加密快照" : "WebDAV 加密快照";
    const choices = notebook ? ["encrypt","decrypt"] : downloads ? ["download","upload"] : ["upload"];
    let kind, busy = false, pending = null;

    function add(name, caption, placeholder = "", secret = false) {
        const label = document.createElement("label");
        label.textContent = caption;
        const input = document.createElement("input");
        input.id = "transfer" + name;
        input.placeholder = placeholder;
        input.autocomplete = "off";
        input.spellcheck = false;
        input.setAttribute("autocorrect", "off");
        input.setAttribute("autocapitalize", "off");
        input.type = secret ? "password" : "text";
        input.maxLength = secret ? 8192 : 4096;
        label.append(input);
        fields.append(label);
        controls.set(name, input);
    }
    function addStyle() {
        const label = document.createElement("label");
        label.textContent = "桶的访问方式";
        const select = document.createElement("select");
        select.id = "transferStyle";
        select.append(new Option("路径式 · 端点/桶名/repo/", "path"),
            new Option("虚拟主机式 · 桶名.域名/repo/", "virtual"));
        label.append(select);
        fields.append(label);
        controls.set("Style", select);
    }
    function clearPasswords() {
        for (const input of controls.values()) if (input.type === "password") input.value = "";
    }
    function forget() {
        clearPasswords();
        pending = null;
    }
    function refresh() {
        dialog.setAttribute("aria-busy", String(busy));
        get("Close").disabled = busy;
        for (const button of modes.children) button.disabled = busy;
        for (const input of controls.values()) input.disabled = busy || Boolean(pending);
        submit.disabled = busy;
        submit.textContent = texts[kind][pending ? 2 : 1];
        fields.hidden = Boolean(pending);
        review.hidden = reset.hidden = !pending;
        reset.disabled = busy;
    }
    function clear() {
        error.textContent = status.textContent = "";
        review.replaceChildren();
        result.replaceChildren();
        result.hidden = true;
    }
    function choose(choice) {
        if (busy || choice === kind) return;
        forget();
        clear();
        fields.replaceChildren();
        controls.clear();
        kind = choice;
        for (const button of modes.children) button.setAttribute("aria-pressed", String(button.dataset.kind === kind));
        if (notebook) {
            const encrypt = kind === "encrypt";
            notify.textContent = (encrypt
                ? "需要独立的单本 data 目录。请保管主密码和密钥备份，目录与附件名在原版格式中仍可见。"
                : "解密会在本地写入明文副本，导入后的笔记库也会保存明文。请妥善保护数据。") +
                "操作前请关闭源工作空间。只生成新目录，原始文件保持不变。";
            add("Source", encrypt ? "单本数据目录" : "已加密的笔记本目录", encrypt ? "/…/data" : "/…/data/笔记本 ID");
            if (!encrypt) add("Backup", "外部密钥备份文件（可选）", "默认使用原数据目录内的备份");
            add("Key", encrypt ? "新主密码" : "笔记本主密码", "", true);
            if (encrypt) add("Repeat", "再次输入新主密码", "", true);
        } else {
            if (s3) {
                notify.textContent = "请使用已创建的专用桶。仅向可信端点发送签名请求和临时令牌。桶内固定使用 repo/，索引未加密，仓库口令仅在本机使用。";
                add("Endpoint", "S3 服务端点", "https://s3.example.com");
                add("Region", "区域", "如 us-east-1");
                add("Bucket", "桶名称", "如 notes-backup");
                addStyle();
                add("AccessKey", "访问密钥 ID", "", true);
                add("Password", "签名密钥", "", true);
                add("SessionToken", "临时会话令牌（可选）", "临时凭据需要填写", true);
            } else {
                notify.textContent = "仅连接可信站点，检查时会发送用户名及专用密码。同步目录下会自动追加 siyuan/repo。仓库口令仅在本机使用，快照索引未加密。";
                add("Endpoint", "WebDAV 根地址", "https://example.com/dav");
                add("Directory", "相对同步目录", "例如 notes");
                add("Username", "用户名");
                add("Password", "WebDAV 专用密码", "", true);
            }
            if (kind === "upload") {
                add("Source", "本地加密仓库绝对路径", "/…/repositories/…");
                add("Expected", "上次下载或发布的版本", "仅首次发布到空目录时留空");
            }
            add("Key", "仓库口令或密钥", kind === "download" ? "只检查远端时可留空" : "", true);
        }
        refresh();
        fields.querySelector("input").focus();
    }
    function line(target, text) {
        const p = document.createElement("p");
        p.textContent = text;
        target.append(p);
    }
    function output(id, title, value) {
        const label = document.createElement("label");
        label.textContent = title;
        const input = document.createElement("input");
        input.readOnly = true;
        input.id = "transfer" + id;
        input.value = value;
        input.onclick = () => input.select();
        const button = document.createElement("button");
        button.textContent = "复制";
        button.onclick = async () => {
            input.focus();
            input.select();
            try {
                await navigator.clipboard.writeText(value);
                button.textContent = "已复制";
            } catch {
                button.textContent = "已选中，请手动复制";
            }
        };
        label.append(input, button);
        result.append(label);
    }
    function showHead(target, head) {
        line(target, head.latest ? "远端快照 " + head.latest + " · 历史列表 " + head.indexes + " 项" : "远端为空");
        if (head.sequence_current === false) line(target, "S3 序号与主版本不一致。请暂停新版本发布，核对主版本和序号引用。");
        if (!head.catalog_current) line(target, "远端历史列表尚未更新。请核对当前快照并重新发布同一版本进行修复。");
    }
    function summary(data) {
        if (kind === "download") {
            showHead(result, data.head);
            output("Output", "新建的加密仓库", data.path);
            output("Token", "请保留此版本供下次发布使用", data.head.token);
            line(result, "可从「加密仓库」恢复到新目录。要延续这份历史，创建快照时请选择保留旧仓库。");
        } else if (kind === "upload") {
            const report = data.report;
            line(result, "已发布 " + report.latest + " · 上传 " + report.uploaded + " 个对象，复用 " + report.reused + " 个");
            if (report.sequence_current === false) line(result, "主版本已发布，S3 序号更新未确认。请核对远端后用同一快照修复。");
            else if (!report.catalog_current) line(result, "主版本已发布，历史列表未更新。请使用相同仓库和新版本号修复历史列表。");
            if (!report.lease_released) line(result, "写入锁释放未确认，请稍后查询远端。");
            if (data.token) output("Token", "请保留此版本供下次发布使用", data.token);
            else line(result, "无法确认该版本仍为最新，请先重新下载并核对远端内容。");
        } else {
            const report = data.report;
            line(result, report.documents + " 篇文档 · " + report.assets + " 个附件 · " + report.av_files + " 个数据库文件");
            output("Output", report.encrypted ? "新建的加密数据目录" : "新建的明文数据目录", data.path);
            line(result, "笔记本 ID " + report.notebook + "。原版格式不能验证是否缺失整个文件，请对照源目录核对。");
            if (report.reset_legacy_settings) line(result, "部分未经认证的旧版设置已恢复为安全默认值。");
        }
        result.hidden = false;
    }
    const act = request => api("transfer", {request});
    function read() {
        const val = name => controls.get(name)?.value || "";
        for (const [name, input] of controls) {
            if (name === "Expected" || name === "Backup" || name === "SessionToken" || (kind === "download" && name === "Key")) continue;
            if (!input.value.trim()) {
                input.focus();
                throw Error("请补全" + input.parentElement.firstChild.textContent + "。");
            }
        }
        const key = val("Key");
        const source = val("Source");
        if (kind === "encrypt") {
            if (key !== val("Repeat")) {
                controls.get("Repeat").focus();
                throw Error("两次输入的主密码不一致。");
            }
            return {kind,source,key};
        }
        if (kind === "decrypt") return {kind,source,key,backup:val("Backup") || null};
        const site = s3 ? {
            provider:"s3",endpoint:val("Endpoint"),region:val("Region"),bucket:val("Bucket"),
            path_style:val("Style") === "path",access_key:val("AccessKey"),secret_key:val("Password"),
            session_token:val("SessionToken") || null
        } : {provider:"webdav",endpoint:val("Endpoint"),directory:val("Directory"),username:val("Username"),password:val("Password")};
        if (kind === "upload") return {kind,site,source,key,expected:val("Expected").trim() || "empty"};
        return {kind,site,key};
    }
    async function inspect(request) {
        if (notebook) {
            line(review, "来源 " + request.source);
            if (request.backup) line(review, "密钥备份 " + request.backup);
            line(review, kind === "encrypt" ? "请确认已妥善保管新密码。" : "请确认允许将解密后的文档和附件保存在本机。");
            pending = request;
            return;
        }
        const {site} = request;
        if (kind === "upload") {
            const info = await act({...request, kind:"review_upload"});
            showHead(review, info.remote);
            line(review, "本地仓库 " + request.source);
            line(review, "待发布快照 " + info.local);
            line(review, info.files.toLocaleString() + " 个文件 · 共 " + info.bytes.toLocaleString() + " 字节");
            line(review, "确认后将向以下位置发送加密对象和可见的索引，并更新远端主版本。");
            pending = {...request, confirmation:info.confirmation};
        } else {
            const head = await act({kind:"head",site});
            if (!head.latest || !request.key) {
                showHead(result, head);
                if (head.latest) line(result, "只检查了远端版本。要下载，请重新输入服务凭据和仓库口令。");
                result.hidden = false;
                return;
            }
            showHead(review, head);
            line(review, "仅下载最新加密快照到本地新仓库。");
            pending = {...request,expected:head.token};
        }
        if (s3) {
            line(review, "端点 " + site.endpoint + " · 区域 " + site.region);
            line(review, "桶 " + site.bucket + " · 目录 repo/ · " + (site.path_style ? "路径式" : "虚拟主机式"));
        } else line(review, site.endpoint.replace(/\/$/, "") + "/" + site.directory + "/siyuan/repo");
    }
    async function execute() {
        if (busy) return;
        clear();
        let request;
        try {
            request = pending || read();
        } catch (err) {
            error.textContent = String(err.message || err);
            return;
        }
        const confirmed = Boolean(pending);
        clearPasswords();
        busy = true;
        refresh();
        status.textContent = confirmed ? "正在" + texts[kind][0] + "，请保持窗口打开…" : "正在核对…";
        try {
            if (confirmed) {
                const task = act(request);
                forget();
                summary(await task);
            } else {
                await inspect(request);
            }
            status.textContent = confirmed ? "已完成" : pending ? "请确认以下操作" : "远端检查已完成";
        } catch (err) {
            forget();
            status.textContent = "";
            error.textContent = String(err.message || err);
        } finally {
            if (!pending) forget();
            busy = false;
            refresh();
            if (pending) reset.focus();
            else if (!result.hidden) result.querySelector("input")?.focus();
            else (controls.get("AccessKey") || controls.get("Password") || controls.get("Key")).focus();
        }
    }
    reset.onclick = () => {
        if (busy) return;
        forget();
        clear();
        refresh();
        (controls.get("AccessKey") || controls.get("Password") || controls.get("Key")).focus();
    };
    form.onsubmit = event => {
        event.preventDefault();
        execute();
    };
    for (const name of choices) {
        const button = document.createElement("button");
        button.dataset.kind = name;
        button.textContent = texts[name][0];
        button.onclick = () => choose(name);
        modes.append(button);
    }
    get("Close").onclick = () => { if (!busy) dialog.close(); };
    dialog.oncancel = event => { if (busy) event.preventDefault(); };
    dialog.onclose = () => {
        forget();
        controls.clear();
        dialog.remove();
    };
    document.body.append(dialog);
    dialog.showModal();
    choose(choices[0]);
}
