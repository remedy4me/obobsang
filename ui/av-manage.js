const $ = key => document.getElementById("manageView"+key);
const types={table:"表格",gallery:"画廊",kanban:"看板",calendar:"日历"};

export function orderedViews(table) {
    const list=new Map();
    for(const [type,views] of Object.entries({table:table.views,gallery:table.galleries,kanban:table.boards,calendar:table.calendars})){
        for(const view of views)list.set(view.id,{...view,type});
    }
    return (table.view_order||[...list.keys()]).map(id=>list.get(id)).filter(Boolean);
}
export function actionFor(active,kind,title,after) {
    if(kind==="move"){
        if(after===active.id) throw Error("不能移动到当前视图之后。");
        return {kind,after:after||null};
    }
    if(kind==="delete")return {kind};
    const name=title.trim();
    if(!["duplicate","rename"].includes(kind)||!name)throw Error("请输入视图名称。");
    if(kind==="rename"&&name===active.name)throw Error("请输入不同的名称。");
    return {kind,name};
}

export function manageViews(views,activeID,throughBlock,preview,save) {
    const active=views.find(v=>v.id===activeID);
    if (!active || $("Dialog")) return;
    const panel=document.createElement("dialog");
    panel.id="manageViewDialog";
    panel.setAttribute("aria-labelledby","manageViewHeading");
    panel.innerHTML=`<form>
        <h3 id="manageViewHeading">管理当前视图</h3>
        <div id="manageViewActive"></div>
        <label>操作<select id="manageViewKind">
            <option value="duplicate">复制视图</option><option value="move">调整顺序</option>
            <option value="rename">重命名视图</option><option value="delete">删除视图</option>
        </select></label>
        <label>视图名称<input id="manageViewTitle" maxlength="256"></label>
        <label hidden>移动到<select id="manageViewAfter"></select></label>
        <p id="manageViewHint"></p>
        <section id="manageViewReview" aria-live="polite" hidden></section>
        <label hidden><input type="checkbox" id="manageViewConfirm">我已核对影响，确认删除此视图及其配置</label>
        <div id="manageViewError" role="alert"></div>
        <div class="row">
            <button id="manageViewCancel" type="button">取消</button>
            <button id="manageViewPreview" type="submit">预览影响</button>
            <button id="manageViewApply" type="button" hidden>应用</button>
        </div>
    </form>`;
    document.body.append(panel);
    const form=panel.querySelector("form");
    const kind=$("Kind"),title=$("Title"),after=$("After"),review=$("Review"),error=$("Error");
    const confirm=$("Confirm"),apply=$("Apply");
    const label=v=>(v.name||"未命名")+" · "+types[v.type];
    $("Active").textContent=label(active);
    after.add(new Option("最前面",""));
    for(const v of views)if(v.id!==activeID)after.add(new Option(label(v)+" 之后",v.id));
    let pending=null;
    const clear=()=>{
        review.replaceChildren();
        error.textContent="";
        confirm.checked=false;
        apply.disabled=true;
        confirm.parentElement.hidden=review.hidden=apply.hidden=true;
        $("Preview").hidden=false;
        pending=null;
    };
    function change(){
        clear();
        const op=kind.value;
        title.parentElement.hidden=!["rename","duplicate"].includes(op);
        after.parentElement.hidden=op!=="move";
        title.value=op==="duplicate"?(active.name||"未命名")+" 副本":active.name;
        after.selectedIndex=views[0].id===activeID && views.length>1?1:0;
        $("Hint").textContent={
            duplicate:throughBlock?"复制显示配置，共用原数据。当前块会打开副本，其他块保留原有的可见视图。":"复制显示配置，共用原数据。使用全部视图的块也能看到副本。",
            rename:"所有使用此视图的文档都会看到新名称。",
            move:"所有文档共用视图顺序。未指定默认视图的块会跟随首个视图。",
            delete:"将删除当前视图的布局、筛选、排序和分组设置。以它为默认视图的块会切换到首个可见视图。此操作不能撤销。"
        }[op];
    }
    function describe(plan,action) {
        const line=text=>{
            const p=document.createElement("p");
            p.textContent=text;
            review.append(p);
        };
        line("保留全部 "+plan.rows+" 行数据。操作后共 "+plan.remaining+" 个视图。");
        line("共 "+plan.mirrors+" 处引用，需要更新 "+plan.impacts.length+" 篇文档。");
        for(const item of plan.impacts)line((item.title||"无标题")+" · "+item.blocks+" 个数据库块");
        if(action.kind==="delete"){
            const next=views.find(v=>v.id===plan.next);
            if(next)line("删除后打开「"+label(next)+"」。");
        }
        review.hidden=apply.hidden=false;
        $("Preview").hidden=true;
        apply.textContent=action.kind==="delete"?"确认删除":"应用";
        apply.classList.toggle("danger",action.kind==="delete");
        apply.disabled=action.kind==="delete";
        confirm.parentElement.hidden=action.kind!=="delete";
    }
    form.onsubmit=async event=>{
        event.preventDefault();
        if(form.inert||pending)return;
        clear();
        form.inert=true;
        try{
            const action=actionFor(active,kind.value,title.value,after.value);
            const plan=await preview(action);
            describe(plan,action);
            pending={action,token:plan.token};
        }catch(e){error.textContent=String(e);}
        finally{form.inert=false;}
    };
    apply.onclick=async ()=>{
        if(form.inert||!pending||apply.disabled||(pending.action.kind==="delete"&&!confirm.checked))return;
        form.inert=true;
        try{
            await save(pending.action,pending.token);
            panel.close();
        }catch(e){
            clear();
            error.textContent=String(e);
        }finally{form.inert=false;}
    };
    confirm.onchange=()=>{apply.disabled=!confirm.checked;};
    title.oninput=after.onchange=clear;
    kind.onchange=change;
    panel.oncancel=e=>{if(form.inert)e.preventDefault();};
    $("Cancel").onclick=()=>{if(!form.inert)panel.close();};
    panel.onclose=()=>panel.remove();
    change();
    panel.showModal();
}
