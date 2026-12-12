// Trusted renderer for transient plugin contributions. No plugin code, HTML,
// icon markup, CSS, URLs or element identifiers enter this layer.
const loaded = new Map();
let toolbar, panel, current, busy = false;
function node(tag,cls,text) {
    const el = document.createElement(tag);
    if (cls) el.className=cls;
    if (text!=null) el.textContent=text;
    return el;
}
function button(cls,text,action) {
    const b=node("button",cls,text);
    b.type="button";
    b.onclick=action;
    return b;
}
function locked(value) {
    busy=value;
    for (const el of [toolbar,panel]) if (el) {
        el.inert=value;
        el.setAttribute("aria-busy", String(value));
    }
}
function dismiss() {
    const previous=current;
    current=null;
    if (previous?.receipt) previous.owner.api("cancel_plugin_panel",{receipt:previous.receipt}).catch(()=>{});
    if (panel) {
        panel.remove();
        panel=null;
    }
}
function detach(name) {
    if (current?.owner.name===name) dismiss();
    loaded.delete(name);
    renderToolbar();
}
export function syncEntry(name,token) {
    const owner=loaded.get(name);
    if (owner && token!==owner.token) detach(name);
}
export function reconcileEntries(plugins) {
    for (const name of loaded.keys()) {
        const record=plugins.find(p=>p.name===name && p.enabled);
        syncEntry(name,record?.storage.token);
    }
}
function renderToolbar() {
    if (!loaded.size) {
        toolbar?.remove();
        toolbar=null;
        return;
    }
    if (!toolbar) {
        toolbar=node("div");
        toolbar.id="pluginEntries";
        toolbar.setAttribute("role","toolbar");
        toolbar.setAttribute("aria-label","当前窗口的插件入口");
        document.querySelector("aside > header").after(toolbar);
    }
    toolbar.replaceChildren();
    for (const owner of loaded.values()) {
        const group=node("div","plugin-entry-group");
        group.dataset.plugin=owner.name;
        const label=node("span","",owner.name);
        label.title="本地插件 · "+owner.name;
        group.append(label);
        if (owner.stale) {
            group.append(button("plugin-entry-reload","刷新入口",()=>invoke(owner,[])));
        } else {
            owner.home.entries.forEach((entry,index) => {
                const context=entry.role==="context", dock=entry.role==="dock";
                const b=button("plugin-entry",context?"···":dock?"▥ "+entry.text:entry.text,
                    ()=>invoke(owner,[{screen:owner.home,index}]));
                b.dataset.role=entry.role;
                b.disabled=!entry.enabled;
                b.title=owner.name+" · "+entry.text+(context?" · 快捷菜单":dock?" · 侧栏":"");
                b.setAttribute("aria-label",b.title);
                if (entry.role==="top" && owner.home.entries[index+1]?.role==="context") {
                    b.oncontextmenu=event=>{
                        event.preventDefault();
                        invoke(owner,[{screen:owner.home,index:index+1}]);
                    };
                }
                group.append(b);
            });
        }
        const clear=button("plugin-entry-clear","×",()=>{if(!busy)detach(owner.name);});
        clear.title="在本窗口卸载入口 · "+owner.name;
        clear.setAttribute("aria-label",clear.title);
        group.append(clear);
        toolbar.append(group);
    }
    locked(busy);
}

export async function mountEntries(api,plugin) {
    if (busy || current?.receipt) throw Error("请先处理正在进行的插件操作。");
    if (!loaded.has(plugin.name) && loaded.size>=8) throw Error("每个窗口最多加载 8 个插件的入口。");
    const owner={api,name:plugin.name,token:plugin.storage.token};
    locked(true);
    try {
        const response=await api("plugin_panel",{name:owner.name,token:owner.token,steps:[]});
        detach(owner.name);
        owner.home=response.screen;
        if (owner.home.entries.length) loaded.set(owner.name,owner);
        renderToolbar();
        return response;
    } finally { locked(false); }
}

function show(owner,steps,result,notice="") {
    dismiss();
    const {screen,receipt,changes=[],messages=[]}=result;
    const state={owner,steps,receipt};
    current=state;
    // This is a persistent, non-modal region. A dialog[open] would block
    // the editor’s save shortcut and reading-position tracking.
    const dialog=node("div");
    dialog.setAttribute("role","complementary");
    panel=dialog;
    panel.id="pluginPanel";
    panel.dataset.kind=screen.kind;
    panel.setAttribute("aria-labelledby","pluginPanelOrigin");
    const header=node("div","plugin-panel-header");
    const origin=node("strong","","插件 · "+owner.name);
    origin.id="pluginPanelOrigin";
    const close=button("plugin-panel-close",receipt?"放弃并关闭":"关闭",()=>{if(!busy)dismiss();});
    header.append(origin,close);
    dialog.onkeydown=e=>{
        if(e.key==="Escape"){
            e.preventDefault();
            e.stopPropagation();
            if(!busy)dismiss();
        }
    };
    dialog.append(header);
    const status=node("p","plugin-panel-notice",notice);
    status.setAttribute("role","status");
    dialog.append(status);
    if (screen.title) dialog.append(node("h3","",screen.title));
    const contents=node("div","plugin-panel-content");
    const exhausted=steps.length>=8;
    screen.rows.forEach((row,i)=>{
        const index=screen.entries.length+i;
        let item;
        if (row.role==="item" || row.role==="button") {
            item=button("plugin-panel-action",row.text,()=>invoke(owner,[...steps,{screen,index}]));
            item.disabled=!row.enabled || !!receipt || exhausted;
        } else if(row.role==="separator")item=node("hr");
        else item=node(row.role==="heading"?"h4":"p","",row.text);
        item.dataset.role=row.role;
        item.style.marginInlineStart=(row.depth*12)+"px";
        contents.append(item);
    });
    for(const text of messages)contents.append(node("p","plugin-panel-message",text));
    dialog.append(contents);
    if(receipt) {
        const grant=node("div","plugin-panel-grant");
        grant.append(node("strong","","尚未保存 · 仅修改此插件的私有数据"));
        const files=node("ul");
        for(const change of changes) {
            const key=node("bdi","",change.key);
            const label=change.after==null?"删除":change.before==null?"新增":"修改";
            const item=node("li");
            item.append(label+" ",key," · "+(change.before??0)+" → "+(change.after??0)+" 字节");
            files.append(item);
        }
        grant.append(files);
        const reject=button("plugin-panel-reject","取消修改",()=>{if(!busy)dismiss();});
        const save=button("plugin-panel-apply","确认保存",event=>{if(event.detail<=1)commit(state);});
        grant.append(reject,save);
        dialog.append(grant);
    } else if (steps.length>1) {
        const previous=steps.at(-1).screen;
        dialog.append(button("plugin-panel-back","返回上一级",()=>{
            if(!busy)show(owner,steps.slice(0,-1),{screen:previous});
        }));
    }
    if(exhausted && !receipt) status.textContent="已达本次交互上限，请重新点击入口。";
    document.body.append(dialog);
    locked(busy);
}

async function invoke(owner,steps) {
    if (busy || loaded.get(owner.name)!==owner) return;
    if (current?.receipt) {
        panel.querySelector(".plugin-panel-reject").focus();
        return;
    }
    locked(true);
    try {
        const result=await owner.api("plugin_panel",{name:owner.name,token:owner.token,steps});
        if(loaded.get(owner.name)!==owner){
            if(result.receipt)await owner.api("cancel_plugin_panel",{receipt:result.receipt});
            return;
        }
        if(!steps.length) {
            owner.home=result.screen;
            owner.stale=false;
            renderToolbar();
            dismiss();
        } else {
            const empty=!result.receipt && !result.screen.rows.length && !result.messages.length;
            show(owner,steps,result,empty?"已执行。":"");
        }
    } catch (error) {
        if(loaded.get(owner.name)===owner)show(owner,[],{screen:owner.home},String(error)+" 可在插件管理中重新加载入口。");
    } finally {
        locked(false);
        panel?.querySelector(".plugin-panel-reject, .plugin-panel-action:enabled")?.focus();
    }
}

async function commit(state) {
    if (busy || current!==state || !state.receipt) return;
    const {owner,receipt}=state;
    locked(true);
    state.receipt=null;
    try {
        const storage=await owner.api("apply_plugin_panel",{receipt});
        owner.token=storage.token;
        owner.stale=true;
        renderToolbar();
        if(current===state)show(owner,[],{screen:owner.home},"已保存。请刷新入口查看最新数据。");
    } catch (error) {
        if(current===state)show(owner,[],{screen:owner.home},String(error));
    } finally {locked(false);}
}
