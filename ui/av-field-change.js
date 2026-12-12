// Every confirmation belongs to one immutable request and one verified revision set.
export function fieldRequest(field, old, into, remove, types) {
    if (!field?.id) throw Error("找不到字段，请刷新后重试。");
    if (types) {
        if (!types.has(field.kind)||!types.has(into)||into===field.kind) throw Error("请选择可用的新类型。");
        return {kind:"convert",field:field.id,into};
    }
    if (old===undefined) return {kind:"delete",field:field.id};
    const has=name=>field.options?.some(o=>o.name===name);
    if (!old || !into || into===old || !has(old) || !has(into)) throw Error("请选择同一字段中的其他选项。");
    return {kind:"merge",field:field.id,old,into,remove_old:!!remove};
}

export function reviewField(field,old,preview,apply,done,types) {
    if (document.getElementById("fieldReview")) return;
    const merge=old!==undefined;
    const panel=document.createElement("dialog");
    panel.id="fieldReview";
    panel.setAttribute("aria-labelledby","fieldReviewTitle");
    panel.innerHTML=`<form>
        <h3 id="fieldReviewTitle"></h3>
        <div id="fieldReviewName"></div>
        <div id="fieldReviewMerge">
            <label><span id="fieldReviewLabel"></span><select id="fieldReviewTarget"></select></label>
            <label><input type="checkbox" id="fieldReviewRemove">同时删除旧选项</label>
        </div>
        <p id="fieldReviewHint"></p>
        <section id="fieldReviewDetails" aria-live="polite" hidden></section>
        <label hidden><input type="checkbox" id="fieldReviewCheck">我已核对影响，确认执行此操作</label>
        <p id="fieldReviewError" role="alert"></p>
        <div class="row"><button id="fieldReviewCancel" type="button">返回</button>
        <button id="fieldReviewPreview" type="submit">预览影响</button>
        <button id="fieldReviewApply" type="button" hidden></button></div>
    </form>`;
    document.body.append(panel);
    const $=id=>document.getElementById("fieldReview"+id);
    const form=panel.querySelector("form"), dest=$("Target"), remove=$("Remove");
    const details=$("Details"), confirm=$("Check"), commit=$("Apply"), error=$("Error");
    $("Title").textContent=merge?"合并选项":types?"转换字段类型":"删除字段";
    $("Name").textContent=(field.name||field.id)+(merge?" · "+old:types?" · "+types.get(field.kind):"");
    $("Merge").hidden=!merge && !types;
    $("Label").textContent=merge?"合并到":"转换为";
    remove.parentElement.hidden=!merge;
    if(types) for(const [kind,label] of types) {
        if(kind!==field.kind) dest.add(new Option(label,kind));
    }
    if(types && ["select","mSelect"].includes(field.kind))dest.value=field.kind==="select"?"mSelect":"select";
    if (merge) for (const item of field.options) {
        if (item.name!==old) dest.add(new Option(item.name,item.name));
    }
    commit.textContent=merge?"确认合并":types?"确认转换":"确认删除";
    let pending;
    const invalidate=()=>{
        pending=null;
        error.textContent="";
        confirm.checked=false;
        confirm.parentElement.hidden=commit.hidden=details.hidden=true;
        commit.disabled=true;
        $("Preview").hidden=false;
        details.replaceChildren();
        $("Hint").textContent=merge
            ? "已选记录和相关规则会改用目标选项，保留目标颜色和说明。"+
                (remove.checked?"旧选项及对应分组也会删除。":"旧选项仍可供后续选择。")+"此操作无法撤销。"
            : types ? "仅支持没有依赖的空白普通字段，或每行最多选择一项时在单选和多选之间转换。不会重新解析已有内容。"
            : "将从数据库所有视图移除该字段，并删除已存储的值和相关设置。此操作无法撤销。";
    };
    function line(text,blocked=false){
        const node=document.createElement("p");
        node.textContent=text;
        if(blocked)node.className="field-review-block";
        details.append(node);
    }
    dest.onchange=remove.onchange=invalidate;
    confirm.onchange=()=>{commit.disabled=!pending || !confirm.checked;};
    form.onsubmit=async event=>{
        event.preventDefault();
        if (form.inert || pending) return;
        form.inert=true;
        invalidate();
        try {
            const request=fieldRequest(field,old,dest.value,remove.checked,types);
            const plan=await preview(request);
            line("保留全部 "+plan.rows+" 行（包括筛选隐藏的行）。");
            if(merge) {
                line("将「"+request.old+"」合并到「"+request.into+"」，影响 "+plan.cells+" 行，其中 "+plan.duplicates+" 行去除重复选择。");
            } else if(types) {
                line(types.get(field.kind)+" → "+types.get(request.into)+"，已有 "+plan.cells+" 个单元格、"+plan.options+" 个选项。");
            } else {
                line("删除 "+plan.cells+" 个已存单元格、"+plan.options+" 个选项及字段设置。");
            }
            for(const item of plan.impacts)line(item);
            details.hidden=false;
            if(plan.blockers.length || !plan.token) {
                line("暂时无法执行，请先处理以下依赖。",true);
                for(const item of plan.blockers)line(item,true);
                return;
            }
            pending={request,token:plan.token};
            $("Preview").hidden=true;
            commit.hidden=confirm.parentElement.hidden=false;
        } catch(e) {error.textContent=String(e);}
        finally {form.inert=false;}
    };
    commit.onclick=async()=>{
        if (form.inert || !pending || !confirm.checked || commit.disabled) return;
        form.inert=true;
        try{
            await apply(pending.request,pending.token);
            panel.close();
            done();
        }catch(e){
            invalidate();
            error.textContent=String(e);
        }finally{form.inert=false;}
    };
    panel.oncancel=e=>{if(form.inert)e.preventDefault();};
    $("Cancel").onclick=()=>{if(!form.inert)panel.close();};
    panel.onclose=()=>panel.remove();
    invalidate();
    panel.showModal();
}
