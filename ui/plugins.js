import {packageLabel,reviewPackage} from "./plugin-store.js";
import {mountEntries, reconcileEntries, syncEntry} from "./plugin-panels.js";

function element(tag, cls, text) {
    const node = document.createElement(tag);
    if (cls) node.className = cls;
    if (text) node.textContent = text;
    return node;
}

function button(cls, text) {
    const node = element("button", cls, text);
    node.type = "button";
    return node;
}

export async function openPlugins(api) {
    if (document.querySelector("#pluginsDialog[open]")) return;
    const panel = element("dialog");
    panel.id = "pluginsDialog";
    panel.setAttribute("aria-labelledby", "pluginsTitle");
    const header = element("div", "row");
    const heading = element("h3", "", "本地插件");
    heading.id = "pluginsTitle";
    const close = button("", "关闭");
    close.id = "pluginsClose";
    header.append(heading, close);

    const help = element("p", "plugin-help",
        "支持思源命令、基础设置和受限插件面板。插件不能使用 Node.js，不能访问文件或网络。编辑器命令仅能读取你单独授权的选区。每次运行都从头加载。每个安装副本最多保存 128 项私有 JSON 数据，单项限 64 KiB，总计限 256 KiB。");
    const warning = element("p", "plugin-warning",
        "请仅安装可信脚本。输入目录或 ZIP 路径，点「检查包」核对名称和版本。同名插件可确认替换。安装仅复制插件清单、入口脚本和可选中英文语言文件，默认禁用。启用后也不会自动运行，「读取命令」及查看设置会执行初始化代码并丢弃数据变更。在此执行的普通命令成功后会保存插件数据。选区命令不保存插件数据。");
    const form = element("form", "row");
    const path = element("input");
    path.id = "pluginPath";
    path.autocomplete = "off";
    path.spellcheck = false;
    path.placeholder = "本地插件目录或 ZIP 文件的绝对路径";
    path.setAttribute("aria-label", path.placeholder);
    const install = button("", "安装副本");
    install.type = "submit";
    install.id = "pluginInstall";
    const inspect = button("", "检查包");
    inspect.id = "pluginInspect";
    form.append(path, inspect, install);

    const summary = element("div", "row");
    const status = element("p");
    status.id = "pluginStatus";
    status.setAttribute("role", "status");
    const refresh = button("", "刷新列表");
    refresh.id = "pluginRefresh";
    summary.append(status, refresh);
    const error = element("p");
    error.id = "pluginError";
    error.setAttribute("role", "alert");
    const list = element("div");
    list.id = "pluginList";
    panel.append(header, help, warning, form, summary, error, list);

    let busy = false;
    let confirmation, review;
    function dismiss() {
        if (confirmation) confirmation.hidden = true;
        confirmation = null;
        review?.remove();
        review = null;
    }
    async function perform(message, task) {
        if (busy) return;
        busy = true;
        panel.setAttribute("aria-busy","true");
        dismiss();
        const active = document.activeElement;
        const controls = panel.querySelectorAll("input:enabled, button:enabled");
        for (const control of controls) control.disabled = true;
        error.textContent = "";
        status.textContent = message;
        try {
            status.textContent = await task();
        } catch (err) {
            status.textContent = "";
            error.textContent = String(err);
        } finally {
            for (const control of controls) control.disabled = false;
            busy = false;
            panel.setAttribute("aria-busy","false");
            if (panel.contains(active) && !active.closest("[hidden]")) active.focus({preventScroll:true});
        }
    }

    function card(plugin) {
        const {name, title, version, author, description, enabled} = plugin;
        const box = element("article","plugin-card");
        box.dataset.name = name;
        const info = element("div","row");
        const label = element("h4","",packageLabel(title || name));
        const toggle = button("plugin-toggle",enabled ? "停用" : "启用");
        toggle.setAttribute("aria-pressed",String(enabled));
        toggle.setAttribute("aria-label",(enabled ? "停用 " : "启用 ")+name);
        info.append(label,toggle);
        const metadata = element("p","plugin-meta",[name,version,author].filter(Boolean).map(packageLabel).join(" · "));
        const desc = element("p","plugin-description",description);
        const controls = element("div","row");
        const load = button("plugin-load","读取命令");
        load.disabled = !enabled;
        const state = element("span","",enabled ? "已启用" : "已禁用");
        const remove = button("plugin-remove","移除副本");
        const clear = button("plugin-clear","清空数据");
        const settings = button("plugin-settings","设置");
        settings.disabled = !enabled;
        const entries = button("plugin-panel-load","加载入口");
        entries.disabled = !enabled;
        const rollback = button("plugin-rollback","回退代码");
        controls.append(state,load,settings,entries);
        if (plugin.previous) {
            rollback.title = "切换到 " + packageLabel(plugin.previous.version);
            controls.append(rollback);
        }
        controls.append(clear,remove);
        const usage = element("p","plugin-usage");
        function showUsage(storage) {
            plugin.storage = storage;
            syncEntry(name,enabled?storage.token:null);
            usage.textContent = "本地数据 · " + storage.keys + " 项 · " + storage.bytes + " 字节";
            clear.hidden = !storage.keys;
        }
        showUsage(plugin.storage);
        const confirm = element("div","plugin-confirmation");
        confirm.hidden = true;
        const cancel = button("plugin-cancel","取消");
        const accept = button("plugin-confirm","确认移除");
        const question = element("p");
        confirm.append(question,cancel,accept);

        const commands = element("div","plugin-commands");
        const messages = element("div","plugin-messages");
        messages.setAttribute("role","log");
        messages.setAttribute("aria-label","插件消息");
        box.append(info,metadata,desc,usage,controls,confirm,commands,messages);

        async function run(key) {
            messages.replaceChildren();
            commands.replaceChildren();
            const response = await api("run_plugin",{name,token:plugin.storage.token,command:key});
            showUsage(response.storage);
            for (const command of response.commands) {
                const btn = button("plugin-command",command.label || command.key);
                btn.dataset.key = command.key;
                btn.title = command.key;
                if (!command.generic) {
                    btn.disabled = true;
                    btn.textContent += " · 请在正文或块编辑器中点「选区命令」";
                }
                if (command.generic && !command.enabled) {
                    btn.disabled = true;
                    btn.textContent += " · 暂不可用";
                }
                btn.onclick = () => perform("正在执行命令…", () => run(command.key));
                commands.append(btn);
            }
            for (const text of response.messages) messages.append(element("p","",text));
            const count = response.commands.length;
            if (response.messages.length) messages.scrollIntoView({block:"nearest"});
            return key === null ? "已读取 " + count + " 条命令" : "命令已执行";
        }
        settings.onclick = () => perform("正在读取设置…", async () => {
            const token = plugin.storage.token;
            const response = await api("plugin_settings",{name,token,submission:null});
            if (!response.settings?.length) return "此插件没有可用的设置项";
            editSettings(name,response.settings,async submission => {
                const saved = await api("plugin_settings",{name,token,submission});
                showUsage(saved.storage);
                commands.replaceChildren();
                messages.replaceChildren(...saved.messages.map(text => element("p","",text)));
                status.textContent = "设置已保存，请重新读取命令";
            });
            return "已读取插件设置";
        });
        load.onclick = () => perform("正在读取命令…", () => run(null));
        toggle.onclick = () => perform("正在更新插件…", async () => {
            await api("set_plugin",{name,token:plugin.storage.token,enabled:!enabled});
            await reload();
            return enabled ? "插件已停用" : "插件已启用，点击「读取命令」运行初始化";
        });
        function ask(action) {
            if (busy) return;
            dismiss();
            const clearing = action === clear;
            const rolling = action===rollback;
            const loading = action===entries;
            question.textContent = rolling
                ? "将「"+name+"」切换至上一份代码 " + packageLabel(plugin.previous.version) + "（署名 " + packageLabel(plugin.previous.author||"未填写") + "，副本摘要 " + plugin.previous.digest.slice(0,12) + "…）并停用？保留当前私有数据。再次运行旧代码可能不兼容新数据，当前代码会保留用于切回。"
                : loading
                ? "在当前窗口为「"+name+"」运行初始化并显示插件按钮？插件可读取自己的数据，不能访问笔记、文件或网络。点击入口将重新运行插件，修改私有数据需另行确认。"
                : clearing
                ? "清空「" + name + "」的全部本地数据？此操作无法撤销。"
                : "移除已安装的「" + name + "」副本、回退副本及全部私有数据？原始文件会保留。";
            accept.textContent = rolling ? "确认回退并停用" : loading ? "授权加载" : clearing ? "确认清空" : "确认移除";
            cancel.onclick = () => {
                dismiss();
                action.focus();
            };
            accept.onclick = () => {
                if (confirmation !== confirm) return;
                if (rolling) return perform("正在恢复上一份代码…", async () => {
                    await api("rollback_plugin",{name,token:plugin.storage.token});
                    await reload();
                    return "已回退代码并停用，当前私有数据已保留";
                });
                if (loading) return perform("正在读取插件入口…", async () => {
                    const response=await mountEntries(api,plugin);
                    messages.replaceChildren(...response.messages.map(text=>element("p","",text)));
                    return response.screen.entries.length ? "已加载。关闭此窗口即可在左上方使用插件入口。" : "没有可用的插件入口。";
                });
                return perform(clearing ? "正在清空数据…" : "正在移除插件副本…", async () => {
                    await api(clearing ? "clear_plugin_data" : "remove_plugin",{name,token:plugin.storage.token});
                    await reload();
                    return clearing ? "已清空本地数据" : "已移除安装副本和本地数据，原始目录已保留";
                });
            };
            confirmation = confirm;
            confirm.hidden = false;
            cancel.focus();
        }
        rollback.onclick = () => ask(rollback);
        entries.onclick = () => ask(entries);
        remove.onclick = () => ask(remove);
        clear.onclick = () => ask(clear);
        return box;
    }

    async function reload() {
        const plugins = await api("plugins");
        reconcileEntries(plugins);
        list.replaceChildren(...plugins.map(card));
        if (!plugins.length) list.append(element("p","plugin-empty","尚未安装本地插件"));
        return "已安装 " + plugins.length + " 个插件";
    }
    path.oninput = () => {
        if (review) status.textContent = "路径已改动，请重新检查";
        dismiss();
    };
    function preview(force) {
        if (busy) return;
        const dir = path.value;
        if (!/^(?:\/|[A-Za-z]:[\\/])/.test(dir)) {
            error.textContent = "请输入本地插件目录或 ZIP 文件的绝对路径。";
            path.focus();
            return;
        }
        return perform("正在检查本地插件…", async () => {
            const result=await api("inspect_plugin_package",{path:dir});
            const commit=async()=>{
                if(path.value!==dir) throw Error("已更改路径，请重新检查");
                await api("apply_plugin_package",{
                    path:dir,name:result.package.name,digest:result.digest,token:result.current?.storage.token??null
                });
                path.value="";
                await reload();
                return result.current?"已替换并停用，私有数据已保留":"已安装，默认禁用";
            };
            // Keep one-click installation for new, unpacked directories.
            if (!force && !result.archive && !result.current) return commit();
            const cancel=()=>{
                if (busy) return;
                dismiss();
                status.textContent="未更改已安装的插件";
                path.focus();
            };
            const box=reviewPackage(result,cancel,()=>{
                if (review!==box) return;
                return perform("正在重新校验并写入副本…",commit);
            });
            review=box;
            error.after(box);
            box.scrollIntoView({block:"nearest"});
            return result.same?"副本内容相同":"请核对下方安装信息";
        });
    }
    inspect.onclick=()=>preview(true);
    form.onsubmit=event=>{event.preventDefault();return preview(false);};
    refresh.onclick = () => perform("正在读取插件列表…",reload);
    close.onclick = () => { if (!busy) panel.close(); };
    panel.oncancel = event => { if (busy) event.preventDefault(); };
    panel.onclose = () => panel.remove();
    document.body.append(panel);
    panel.showModal();
    await refresh.onclick();
    path.focus();
}

// The plugin provides only bounded plain text. Never attach its DOM attributes,
// scripts, styles or event listeners to the desktop.
function editSettings(name, fields, save) {
    const panel = element("dialog");
    panel.id = "pluginSettings";
    panel.setAttribute("aria-labelledby","pluginSettingsTitle");
    const heading = element("h3","","插件设置 · " + name);
    heading.id = "pluginSettingsTitle";
    panel.append(heading,element("p","plugin-warning",
        "设置保存在此插件的本地数据中，未加密。请勿填写密码或密钥。保存时会执行插件代码。"));
    const inputs = fields.map(field => {
        const label = element("label");
        label.append(element("strong","",field.title));
        const control = element(field.kind === "select" ? "select" : field.kind === "textarea" ? "textarea" : "input");
        if (field.kind === "select") {
            for (const choice of field.choices) control.add(new Option(choice.label,choice.value));
        } else if (field.kind === "checkbox") {
            control.type = "checkbox";
            control.checked = field.value === "true";
        }
        control.autocomplete = "off";
        control.spellcheck = false;
        control.value = field.value;
        label.append(control);
        if (field.description) label.append(element("small","",field.description));
        panel.append(label);
        return control;
    });
    const actions = element("div","row");
    const cancel = button("plugin-settings-cancel","取消");
    const confirm = button("plugin-settings-save","保存设置");
    const problem = element("p");
    problem.setAttribute("role","alert");
    actions.append(cancel,confirm);
    panel.append(problem,actions);
    panel.oncancel = event => { if (confirm.disabled) event.preventDefault(); };
    panel.onclose = () => panel.remove();
    cancel.onclick = () => panel.close();
    confirm.onclick = async () => {
        problem.textContent = "";
        const values = inputs.map(input => input.type === "checkbox" ? String(input.checked) : input.value);
        const controls = [...inputs,cancel,confirm];
        controls.forEach(c => c.disabled = true);
        try {
            await save({fields,values});
            panel.close();
        } catch (err) {
            problem.textContent = String(err);
            controls.forEach(c => c.disabled = false);
            problem.scrollIntoView({block:"nearest"});
        }
    };
    document.body.append(panel);
    panel.showModal();
}
