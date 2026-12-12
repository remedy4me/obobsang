const $ = id=>document.getElementById("insertAv"+id);
const layoutNames = {table:"表格",gallery:"画廊",kanban:"看板",calendar:"日历"};

// Keep the active note locked until the modal closes. In particular, there
// must be no gap between its captured revision and the insertion request.
function dialog(title,fields,submit) {
    const panel=document.createElement("dialog");
    panel.id="insertAvDialog";
    panel.setAttribute("aria-labelledby","insertAvHeading");
    panel.innerHTML=`<form>
        <h3 id="insertAvHeading"></h3>
        ${fields}
        <div id="insertAvError" role="alert"></div>
        <div class="row"><button id="insertAvCancel" type="button">取消</button>
            <button id="insertAvSubmit" type="submit"></button></div>
    </form>`;
    document.body.append(panel);
    $("Heading").textContent=title;
    $("Submit").textContent=submit;
    const form=panel.querySelector("form");
    return (save,dirty)=>new Promise(resolve=>{
        let saved;
        const cancel=()=>{
            if(!form.inert && (!dirty() || confirm("放弃未保存的修改？")))panel.close();
        };
        $("Cancel").onclick=cancel;
        panel.oncancel=event=>{event.preventDefault();cancel();};
        panel.onclose=()=>{panel.remove();resolve(saved);};
        form.onsubmit=async event=>{
            event.preventDefault();
            if(form.inert || $("Submit").disabled)return;
            form.inert=true;
            $("Error").textContent="";
            try {
                saved=await save();
                panel.close();
            } catch(reason) {
                $("Error").textContent=String(reason);
                form.inert=false;
            }
        };
        panel.showModal();
    });
}

export function renameDatabase(name,save) {
    const run=dialog("数据库改名",`
        <label>数据库名称<input id="insertAvName" maxlength="256" required autofocus></label>
        <p>所有引用这个数据库的文档都会看到新名称。各视图的名称保持不变。</p>`,"保存名称");
    const input=$("Name");
    input.value=name;
    const changed=()=>input.value.trim()!==name;
    $("Submit").disabled=true;
    input.oninput=()=>{$("Submit").disabled=!changed()||!input.value.trim();};
    return run(()=>save(input.value.trim()),changed);
}

export function insertion(data,request) {
    const {name,primary,select,file,view,mode,position,after}=request;
    const index=position==="start"?0:position==="end"?data.blocks:Number(after);
    if(!Number.isSafeInteger(index) || index<0 || index>data.blocks ||
        (position==="after" && !index))throw Error("请选择文档中已有的块位置。");
    if(mode==="create"){
        if(!name.trim() || !primary.trim() || !select.trim())throw Error("请填写数据库名称和两个字段名。");
        if(primary.trim()===select.trim())throw Error("初始字段名称不能重复。");
        return {index,source:{kind:"create",name:name.trim(),primary:primary.trim(),select:select.trim()}};
    }
    const db=data.databases.find(item=>String(item.file)===file);
    if(!db?.views.some(v=>v.id===view))throw Error("请选择已有数据库和视图。");
    return {index,source:{kind:"existing",file:db.file,file_revision:db.revision,view}};
}

export async function insertDatabase(api,key) {
    const data={blocks:await api("database_slot_count",key),databases:[]};
    const run=dialog("插入数据库",`
        <label>插入方式<select id="insertAvMode">
            <option value="create">新建空白数据库</option>
            <option value="existing">插入已有数据库</option>
        </select></label>
        <section id="insertAvCreate">
            <label>数据库名称<input id="insertAvName" maxlength="256" placeholder="例如：项目清单" autofocus></label>
            <div><label>主键字段<input id="insertAvPrimary" maxlength="128" value="名称"></label>
                <label>单选字段<input id="insertAvSelect" maxlength="128" value="状态"></label></div>
            <p>创建后可直接添加行。在「选项管理」中设置单选项，在「字段管理」中添加其他列。</p>
        </section>
        <section id="insertAvExisting" hidden>
            <label>数据库<select id="insertAvFile"></select></label>
            <label>默认视图<select id="insertAvView"></select></label>
            <p id="insertAvHint"></p>
        </section>
        <label>插入位置<select id="insertAvPosition">
            <option value="end">文档末尾</option><option value="start">文档开头</option>
            <option value="after">指定顶层块之后</option>
        </select></label>
        <label hidden>块序号<input type="number" min="1" step="1" value="1" id="insertAvAfter"></label>
        <p>保存后将打开数据库。普通文本笔记会转为块文档，可在历史记录中恢复。</p>`,"创建并打开");
    function views(){
        const db=data.databases.find(v=>String(v.file)===$("File").value);
        $("View").replaceChildren();
        for(const view of db?.views||[])
            $("View").add(new Option((layoutNames[view.layout]||view.layout)+" · "+(view.name||view.id),view.id));
        $("Hint").textContent=db?"与原数据库共享数据和配置。本块可以单独指定默认视图。":"当前文档没有可用的已有数据库，请先新建。";
    }
    $("File").onchange=views;
    let loaded=false;
    $("Mode").onchange=async ()=>{
        const create=$("Mode").value==="create";
        $("Existing").hidden=create;
        $("Create").hidden=!create;
        $("Submit").textContent=create?"创建并打开":"插入并打开";
        $("Error").textContent="";
        if (!create && !loaded) {
            const panel=$("Dialog");
            $("Submit").disabled=$("Mode").disabled=true;
            $("Hint").textContent="正在读取可用数据库…";
            try {
                const catalog=await api("database_catalog",key);
                if (!panel.open) return;
                data.databases=catalog.databases;
                for(const item of data.databases)
                    $("File").add(new Option((item.name||"未命名数据库")+" · "+item.id,String(item.file)));
                views();
                loaded=true;
            } catch(reason) {
                if (!panel.open) return;
                $("Hint").textContent="";
                $("Error").textContent=String(reason);
            } finally {
                if (panel.open) $("Mode").disabled=false;
            }
        }
        $("Submit").disabled=!create && !data.databases.length;
    };
    const after=$("After");
    after.max=String(data.blocks);
    after.placeholder="1 – "+data.blocks;
    $("Position").options[2].disabled=!data.blocks;
    $("Position").options[2].textContent+="（共 "+data.blocks+" 块）";
    $("Position").onchange=()=>{
        after.parentElement.hidden=after.disabled=$("Position").value!=="after";
    };
    $("Position").onchange();
    const draft=()=>$("Name").value!=="" || $("Primary").value!=="名称" || $("Select").value!=="状态";
    return run(()=>api("insert_database",{...key,...insertion(data,{
        mode:$("Mode").value,position:$("Position").value,after:after.value,
        name:$("Name").value,primary:$("Primary").value,select:$("Select").value,
        file:$("File").value,view:$("View").value,
    })}),draft);
}
