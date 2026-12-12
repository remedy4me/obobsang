// The dialog owns the authorization step; plugins never run in the WebView.
// Source outside the selection is not included in this module's input.
export function editorCommand(api,selection,block=null) {
    if (document.getElementById("editorCommandDialog")) throw Error("请先关闭其他选区命令。");
    if (new TextEncoder().encode(selection.text).length>65536) throw Error("选区超过 64 KiB，请缩小范围。");
    const panel=document.createElement("dialog");
    panel.id="editorCommandDialog";
    panel.setAttribute("aria-labelledby","editorCommandTitle");
    panel.innerHTML=`
      <div class="row"><h3 id="editorCommandTitle">选区命令</h3>
        <button id="editorCommandCancel">取消</button></div>
      <p id="editorCommandScope"></p>
      <div class="command-picker">
        <select id="editorCommandPlugin" aria-label="已启用插件"></select>
        <button id="editorCommandLoad">读取命令</button>
        <select id="editorCommandKey" aria-label="编辑器命令" disabled></select>
        <button id="editorCommandPreview" disabled></button>
      </div>
      <div id="editorCommandEvents">
        <p id="editorCommandMenuScope"></p>
        <p id="editorCommandMenuBlockScope"></p>
        <div class="row">
          <button id="editorCommandMenuContent" disabled></button>
          <button id="editorCommandMenuBlock" disabled hidden>授权整块并读取块菜单</button>
        </div>
        <div id="editorCommandMenuList" role="group" aria-label="插件菜单"></div>
      </div>
      <p id="editorCommandGrant"></p>
      <div class="command-comparison">
        <div><strong id="editorCommandBeforeTitle"></strong><pre id="editorCommandBefore" tabindex="0"></pre></div>
        <div id="editorCommandResult" hidden><strong>预览结果</strong><pre id="editorCommandAfter" tabindex="0"></pre></div>
      </div>
      <details id="editorCommandExact" hidden><summary>核对转义文本和空白字符</summary>
        <pre id="editorCommandEscapes"></pre>
      </details>
      <div id="editorCommandMessages" hidden><strong>来自插件的消息</strong><pre></pre></div>
      <p id="editorCommandError" role="alert"></p>
      <div class="row"><span id="editorCommandStatus" role="status"></span>
      <button id="editorCommandApply" hidden></button></div>`;
    const $=name=>panel.querySelector("#editorCommand"+name);
    const plugin=$("Plugin"), command=$("Key"), preview=$("Preview"), apply=$("Apply");
    const empty=selection.start===selection.end;
    const where=selection.path ? "第 "+(selection.path[0]+1)+" 块的单个文字片段" : "纯文本正文";
    $("Scope").textContent=where+" · 仅本次运行。初始化不读取正文。预览时插件可读下方授权内容及自身的本地数据，不能读取文档其他内容。插件数据变更不会保存。";
    $("BeforeTitle").textContent=empty ? "光标处插入" : "将授权读取的文字";
    $("Before").textContent=empty ? "空选区 · 不发送正文" : selection.text;
    preview.textContent=empty ? "运行并预览" : "授权选区并预览";
    const list=$("MenuList");
    $("MenuContent").textContent=empty?"打开空光标菜单":"授权选区并读取菜单";
    $("MenuBlock").hidden=!block;
    $("MenuBlockScope").textContent=block ?
        "仅块菜单额外获得块 ID "+block.id+" 和类型 "+block.block_type+"。下方是完整块文字。" :
        selection.path?"如需块菜单，请全选只含一个文字片段的段落或标题。":"";
    let plugins=[], busy=false, receipt, menuReceipt, replacement, result;
    const current=()=>plugins.find(p=>p.name===plugin.value);
    const show=text=>{ $("Status").textContent=text; };
    const error=text=>{ $("Error").textContent=String(text); };
    // Keep bidi controls from changing the apparent order of authorization text.
    const exact=text=>JSON.stringify(text).replace(/[\u200b-\u200f\u202a-\u202e\u2066-\u2069\ufeff]/gu,
        c=>"\\u"+c.charCodeAt(0).toString(16).padStart(4,"0"));
    function release() {
        for(const key of [receipt,menuReceipt]){
            if(key)api("cancel_editor_command",{receipt:key}).catch(()=>{});
        }
        receipt=menuReceipt=null;
    }
    function reset() {
        release();
        list.replaceChildren();
        replacement=null;
        error("");
        show("");
        apply.hidden=$("Result").hidden=$("Messages").hidden=true;
        $("Exact").hidden=empty;
        $("Escapes").textContent="原文 "+exact(selection.text);
        $("After").textContent=$("Messages").querySelector("pre").textContent="";
        $("Grant").textContent=command.value ? plugin.value+" / "+exact(command.value)+
            (empty ? " 将获得一个空光标。" : " 将获得下方选区的副本。") : "";
    }
    function choosePlugin() {
        command.replaceChildren();
        command.disabled=preview.disabled=true;
        reset();
        $("Load").disabled=$("MenuContent").disabled=$("MenuBlock").disabled=!current();
        $("MenuScope").textContent=current() ?
            "插件 "+plugin.value+" · 点击下方菜单按钮将发送本次授权内容，选择菜单项会重新发送同一份内容，仅预览，不会直接写入。" : "";
    }
    async function perform(text,action) {
        if (busy || !panel.open) return;
        busy=panel.inert=true;
        panel.setAttribute("aria-busy","true");
        show(text);
        error("");
        try { await action(); }
        catch (e) { show("");error(e); }
        finally {
            busy=panel.inert=false;
            panel.setAttribute("aria-busy","false");
        }
    }
    plugin.onchange=choosePlugin;
    command.onchange=reset;
    $("Load").onclick=()=>{
        if (busy || !current()) return;
        choosePlugin();
        perform("正在读取命令，未发送选区…",async()=>{
            const data=await api("run_plugin",{name:plugin.value,token:current().storage.token,command:null});
            for (const item of data.commands) {
                if (item.editor) command.add(new Option(item.label || item.key,item.key));
            }
            command.disabled=preview.disabled=!command.options.length;
            reset();
            if (command.disabled) show("此插件未注册编辑器命令。");
        });
    };
    preview.onclick=()=>{
        if (busy || !current() || !command.value) return;
        reset();
        perform("正在进行只读预览…",async()=>{
            const data=await api("preview_editor_command",{name:plugin.value,token:current().storage.token,
                command:command.value,selection});
            showPreview(data);
        });
    };
    function showMessages(data) {
        if(data.messages.length){
            $("Messages").hidden=false;
            $("Messages").querySelector("pre").textContent=data.messages.join("\n");
        }
    }
    function showPreview(data) {
        receipt=data.receipt;
        replacement=data.replacement;
        showMessages(data);
        if (replacement!=null) {
            $("Result").hidden=$("Exact").hidden=false;
            $("After").textContent=replacement==="" ? "（删除全部所选文字）" : replacement;
            $("Escapes").textContent="原文 "+exact(selection.text)+"\n结果 "+exact(replacement);
        }
        if (receipt) {
            apply.hidden=false;
            apply.textContent=empty?"插入到光标":replacement===""?"删除所选文字":"替换所选文字";
        }
        show((receipt?"尚未写入 · 3 分钟内可应用":"未产生文本修改")+
            (data.discarded_data?" · 已丢弃插件数据变更":""));
    }

    function runItem(ticket,index,label,scope) {
        if(busy || !ticket || ticket!==menuReceipt)return;
        menuReceipt=null;
        reset();
        $("Grant").textContent=plugin.value+" / "+(scope===block?"块菜单":"选区菜单")+" / "+exact(label);
        perform("正在重新核对授权内容与菜单…",async()=>{
            showPreview(await api("preview_editor_menu",{receipt:ticket,index}));
        });
    }
    function menu(scope) {
        if(busy || !current() || !scope)return;
        reset();
        $("Grant").textContent=plugin.value+" / "+(scope===block?"块菜单":"选区菜单");
        perform("正在读取插件菜单…",async()=>{
            const data=await api("open_editor_menu",{name:plugin.value,token:current().storage.token,selection,scope});
            const ticket=menuReceipt=data.receipt;
            showMessages(data);
            data.menu.forEach((row,index)=>{
                const item=document.createElement(row.role==="item"?"button":row.role==="separator"?"hr":"strong");
                item.textContent=row.text;
                item.style.marginInlineStart=(row.depth*14)+"px";
                if(row.role==="item"){
                    item.className="editor-event-item";
                    item.type="button";
                    item.dataset.index=String(index);
                    item.disabled=!row.enabled || !ticket;
                    item.onclick=()=>runItem(ticket,index,row.text,scope);
                }
                list.append(item);
            });
            show((ticket?"选择一项预览 · 菜单 3 分钟内有效":"此插件没有可用的菜单项")+
                (data.discarded_data?" · 已丢弃插件数据变更":""));
        });
    }
    $("MenuContent").onclick=()=>menu({kind:"open-menu-content"});
    $("MenuBlock").onclick=()=>menu(block);
    apply.onclick=event=>{
        if (busy || !receipt || event.detail>1) return;
        const key=receipt;
        receipt=null;
        apply.hidden=true;
        perform("正在应用…",async()=>{
            const revision=await api("apply_editor_command",{id:selection.id,receipt:key});
            result={revision,end:selection.start+replacement.length};
            panel.close();
        });
    };
    $("Cancel").onclick=()=>{if (!busy) panel.close();};
    panel.oncancel=event=>{if (busy) event.preventDefault();};
    document.body.append(panel);
    panel.showModal();
    return new Promise(resolve=>{
        panel.onclose=()=>{
            release();
            panel.remove();
            resolve(result);
        };
        perform("正在读取已启用插件…",async()=>{
            plugins=(await api("plugins")).filter(item=>item.enabled);
            for (const item of plugins) plugin.add(new Option(item.title+" · "+item.name,item.name));
            choosePlugin();
            if (!plugins.length) show("请先在「插件」中安装并启用可信插件。");
        });
    });
}
