// A space owns one SQLite database. Even when two databases happen to have
// the same note IDs, changes must reach only windows of the current process.
export const space = await window.__TAURI__.core.invoke("dispatch", {action:{op:"space_context"}});
export const spaceTitle = space.current.id === "default" ? "obobsang" : space.current.name + " · obobsang";

export async function switchSpace(api, notify, restart) {
    if (document.querySelector("dialog[open]")) return;
    const catalog = await api("space_list");
    if (document.querySelector("dialog[open]")) return;

    const panel = document.createElement("dialog");
    panel.id = "spaceDialog";
    panel.setAttribute("aria-labelledby","spaceHeading");
    panel.innerHTML = `<div class="row">
        <h3 id="spaceHeading">切换工作空间</h3>
        <button id="spaceClose" aria-label="关闭">×</button>
    </div>
    <p>每个工作空间独立保存笔记、附件和备份。选择后会打开或切换到对应窗口，当前窗口会保留。</p>
    <div id="spaceEntries" aria-label="本地工作空间"></div>
    <p id="spaceWarning" hidden></p>
    <fieldset id="spaceStartup" hidden>
        <legend>下次启动</legend>
        <label><input type="checkbox" id="spaceRemember"> 打开上次使用的工作空间</label>
        <p>所有本地库共用此开关。关闭后打开默认库。明确指定工作空间或文件时优先处理打开请求。</p>
        <label><input type="checkbox" id="spaceResume"> 在本库恢复主窗口的文档和滚动位置</label>
        <p>仅记录笔记本、文档编号、版本和滚动位置。关闭会清除本库的位置，不保留未保存的内容。</p>
        <p id="spaceStartupNotice" role="status"></p>
        <button id="spaceStartupSave" type="button">保存启动设置</button>
    </fieldset>
    <form id="spaceForm">
        <label for="spaceKind">打开方式</label>
        <select id="spaceKind">
            <option value="name">新建空白工作空间</option>
            <option value="path">使用思源目录的独立副本</option>
        </select>
        <label id="spaceLabel" for="spaceInput"></label>
        <input id="spaceInput" autocomplete="off" required>
        <p id="spaceHint"></p>
        <div id="spaceError" role="alert"></div>
        <button id="spaceOpen"></button>
    </form>`;
    const $ = id => panel.querySelector("#space" + id);
    if (restart) {
        try {
            const session=await restart.settings();
            if (document.querySelector("dialog[open]")) return;
            $("Startup").hidden=false;
            $("Remember").checked=session.remember;
            $("Resume").checked=session.enabled;
            if (session.version==="invalid") {
                $("StartupNotice").textContent="原设置无法读取。重置会清除这个配置目录中所有工作空间的启动和位置记录。";
                $("StartupSave").textContent="重置并保存启动设置";
            } else if (session.notice) $("StartupNotice").textContent=session.notice;
            $("StartupSave").onclick=async()=>{
                if (panel.inert || !panel.open) return;
                panel.inert=true;
                panel.setAttribute("aria-busy","true");
                try {
                    await restart.configure(session.version,$("Remember").checked,$("Resume").checked);
                    panel.close();
                    notify("启动设置已保存");
                } catch (e) { $("StartupNotice").textContent=String(e); }
                finally { panel.inert=false; panel.setAttribute("aria-busy","false"); }
            };
        } catch(e) {
            $("Startup").hidden=false;
            $("Startup").disabled=true;
            $("StartupNotice").textContent=String(e);
        }
    }
    const values = {name:"",path:""};
    let mode = "name";
    function update() {
        values[mode] = $("Input").value;
        mode = $("Kind").value;
        const local = mode === "name";
        $("Label").textContent = local ? "名称" : "目录绝对路径";
        $("Input").value = values[mode];
        $("Input").placeholder = local ? "例如 工作笔记" : "工作空间或 data 目录";
        $("Input").maxLength = local ? 256 : 4096;
        $("Hint").textContent = local
            ? "同名工作空间相互独立，可以通过列表里的编号区分。"
            : "原目录只用于读取。首次打开时请核对路径后选择是否导入。以后可以从上方列表离线打开副本。";
        $("Open").textContent = local ? "新建并打开" : "打开独立副本";
        $("Error").textContent = "";
    }
    async function open(args) {
        if (panel.inert || !panel.open) return;
        panel.inert = true;
        panel.setAttribute("aria-busy","true");
        $("Error").textContent = "";
        const previous = $("Open").textContent;
        $("Open").textContent = "正在打开…";
        try {
            await api("open_space",args);
            panel.close();
            notify("已打开工作空间窗口");
        } catch (error) {
            $("Error").textContent = String(error);
        } finally {
            $("Open").textContent = previous;
            panel.inert = false;
            panel.setAttribute("aria-busy","false");
        }
    }
    for (const item of catalog.items) {
        const button = document.createElement("button");
        const name = document.createElement("b");
        const detail = document.createElement("small");
        name.textContent = item.name;
        detail.textContent = item.id === "default" ? "默认本地库" :
            (item.linked ? "思源目录副本" : "本地库") + " · " + item.id.slice(0,10);
        button.disabled = item.id === space.current.id;
        if (button.disabled) {
            button.setAttribute("aria-current","true");
            detail.textContent += " · 当前";
        }
        button.dataset.space = item.id;
        button.append(name,detail);
        button.onclick = () => open({id:item.id});
        $("Entries").append(button);
    }
    if (catalog.unreadable) {
        $("Warning").textContent = "有 " + catalog.unreadable + " 条本地工作空间记录无法识别，已跳过。";
        $("Warning").hidden = false;
    }
    $("Close").onclick = () => panel.close();
    $("Kind").onchange = update;
    $("Form").onsubmit = event => {
        event.preventDefault();
        const input = $("Input").value;
        if (!input.trim()) {
            $("Error").textContent = "请输入名称或目录路径。";
            return;
        }
        void open({[mode]:mode === "name" ? input.trim() : input});
    };
    panel.oncancel = event => { if (panel.inert) event.preventDefault(); };
    panel.onclose = () => panel.remove();
    document.body.append(panel);
    update();
    panel.showModal();
}
