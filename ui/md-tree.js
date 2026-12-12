// Both directions use a fresh, scope-bound manifest and opt-in attachment list.
export function pickFiles(plan, indices) {
    let bytes=0;
    const unique=new Set(indices);
    for(const i of unique){
        if (!Number.isInteger(i) || !plan.files[i]) throw Error("请重新预览附件。");
        bytes+=plan.files[i].bytes;
        if (bytes>128*1024*1024) throw Error("所选附件超过 128 MiB，请减少选择。");
    }
    return {choice:{token:plan.token,files:[...unique]},bytes};
}
export async function markdownTransfer(api,options) {
    const importing=!options.key;
    const panel=document.createElement("dialog");
    panel.id="mdTransfer";
    panel.setAttribute("aria-labelledby","mdHeading");
    panel.innerHTML=`
        <h2 id="mdHeading"></h2>
        <section id="mdInputs">
            <label>本地目录<input id="mdPath" maxlength="4096" placeholder="Markdown 目录的绝对路径"></label>
            <label>目标位置<select id="mdTarget"></select></label>
            <label><input type="checkbox" id="mdWrap" checked> 用所选目录名创建父文档</label>
            <p>导入所有 .md 和 .markdown 文件。文件和同名目录合并为一篇父文档。跳过隐藏项。</p>
        </section>
        <label id="mdExportScope"><input type="checkbox" id="mdDescendants" checked> 包含未回收的子文档</label>
        <section id="mdManifest" hidden>
            <b id="mdCount"></b><ol id="mdPages"></ol>
            <section id="mdAssets">
                <div class="row"><strong>仅复制勾选的附件</strong><button id="mdToggle">全选</button></div>
                <div id="mdFiles"></div>
            </section>
            <p id="mdNotice"></p>
        </section>
        <p id="mdStatus" role="status"></p>
        <div class="row"><button id="mdCancel">取消</button><button id="mdPreview">预览</button><button id="mdApply" disabled></button></div>`;
    const el=name=>panel.querySelector("#md"+name);
    let result,plan,request,busy=false;
    const paths=el("Files"), targets=el("Target"),apply=el("Apply"),status=el("Status");
    el("Heading").textContent=importing?"导入 Markdown 目录":"导出 Markdown 压缩包";
    el("Inputs").hidden=!importing;
    el("ExportScope").hidden=importing;
    apply.textContent=importing?"导入副本":"导出 ZIP";
    if(importing){
        el("Path").value=options.path;
        for(const b of options.books) targets.add(new Option(b.name+" · 根目录",String(b.id)));
        targets.value=String(options.book);
        if(options.current){
            targets.add(new Option("当前文档下 · "+(options.current.title||"无标题"),"current"));
        }
    }
    function invalidate() {
        plan=request=null;
        apply.disabled=el("Manifest").hidden=true;
        status.textContent="请先预览文档和附件清单。";
    }
    function selection(){
        return pickFiles(plan,Array.from(paths.querySelectorAll("input:checked"),box=>Number(box.value)));
    }
    function update() {
        try{
            const {choice,bytes}=selection();
            status.textContent="已勾选 "+choice.files.length+" / "+plan.files.length+" 个附件 · "+Math.ceil(bytes/1024).toLocaleString()+" KiB";
            apply.disabled=false;
        } catch(error){status.textContent=String(error);apply.disabled=true;}
        el("Toggle").textContent=paths.querySelector("input:not(:checked)")?"全选":"取消全选";
    }
    function show() {
        el("Count").textContent=plan.pages.length+" 篇文档 · "+plan.links+" 处内部链接";
        el("Pages").replaceChildren(...plan.pages.map(page=>{
            const row=document.createElement("li");
            row.style.marginInlineStart=Math.min(12,page.depth)*12+"px";
            row.textContent=page.title+(page.synthetic?" · 目录":" · "+page.path);
            return row;
        }));
        el("Assets").hidden=!plan.files.length;
        paths.replaceChildren(...plan.files.map((file,index)=>{
            const label=document.createElement("label");
            const check=document.createElement("input");
            check.type="checkbox";check.value=String(index);
            label.append(check,"第 "+(file.page+1)+" 篇 · "+file.path+" · "+Math.ceil(file.bytes/1024).toLocaleString()+" KiB");
            return label;
        }));
        el("Notice").textContent=(plan.omitted?plan.omitted+" 处未解析或不支持的内容会简化。":"")+
            "未选的附件只保留文字。网页链接保留，不下载远程内容。"+(importing?"同一附件在不同文档中分别复制。":"分享前请检查文档和附件中的隐私信息。");
        el("Manifest").hidden=false;
        update();
    }
    async function run(label,fn){
        if(busy || !panel.open) return;
        busy=panel.inert=true;
        panel.setAttribute("aria-busy","true");
        status.textContent=label;
        try{await fn();}
        catch(error){invalidate();status.textContent=String(error);}
        finally{busy=panel.inert=false;panel.setAttribute("aria-busy","false");}
    }
    const preview=()=>run("正在核对目录和依赖文件…",async()=>{
        const current=targets.value==="current"?options.current:null;
        request=importing?{
            path:el("Path").value,
            to:{book:current?.book??Number(targets.value),parent:current?.id??null,wrap:el("Wrap").checked}
        }:{...options.key,tree:el("Descendants").checked};
        plan=await api(importing?"preview_md_folder":"preview_md_export",request);
        show();
    });
    paths.onchange=update;
    el("Toggle").onclick=()=>{
        const checked=!!paths.querySelector("input:not(:checked)");
        for (const box of paths.querySelectorAll("input")) box.checked=checked;
        update();
    };
    el("Inputs").oninput=targets.onchange=el("Wrap").onchange=invalidate;
    el("Descendants").onchange=preview;
    el("Preview").onclick=preview;
    el("Cancel").onclick=()=>{if(!busy)panel.close();};
    panel.oncancel=e=>{if(busy)e.preventDefault();};
    apply.onclick=()=>run("正在复核并保存…",async()=>{
        const value=await api(importing?"import_md_folder":"export_md_tree",{...request,choice:selection().choice});
        result=importing?{ids:value,book:request.to.book}:value;
        panel.close();
    });
    document.body.append(panel);
    try{
        const done=new Promise(resolve=>panel.onclose=resolve);
        panel.showModal();
        if(importing){invalidate();el("Path").focus();}
        else preview();
        await done;
        return result;
    }finally{panel.remove();}
}
