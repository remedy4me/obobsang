// The WebView never parses or executes a formula. Both preview and commit
// use the Rust interpreter against an explicit database revision.
const $ = id=>document.getElementById(id);
const supported = new Set(["template","block","text","number","select","mSelect","date","checkbox","email","url","phone","relation"]);

export function storedCell(cell, host) {
    if (cell.stored==null) return cell;
    const display=document.createElement("small");
    display.className="av-rendered";
    display.textContent=cell.text || "（显示结果为空）";
    display.title="显示模板结果，下方可编辑原值";
    host.append(display);
    return {...cell,text:cell.stored};
}

export function fieldAction(field) {
    return ".action{index .id_mod "+JSON.stringify(field.id)+"}";
}
export function validDraft(field,name,source) {
    const size=new TextEncoder().encode(source).length;
    if (!field && !name.trim()) return "请填写新字段名。";
    if (!field && !source.trim()) return "请输入模板内容。";
    if (source.includes("\0") || size>32768) return "模板含有无效字符或超过 32 KiB。";
    return "";
}
export function formulaControls(table,ready,preview,save) {
    const open=$("tableFormulaOpen"), notice=$("tableFormulaNotice");
    const errors=table.formulas.filter(f=>f.error);
    const fields=new Map(table.fields.map(f=>[f.id,f]));
    open.hidden=!fields.size;
    open.disabled=false;
    open.textContent=table.formulas.length?"公式 · "+table.formulas.length:"公式";
    notice.hidden=!errors.length;
    notice.textContent=errors.slice(0,3).map(f=>"「"+(fields.get(f.id)?.name||f.id)+"」"+f.error).join("。");
    if (errors.length>3) notice.textContent+="。共 "+errors.length+" 个模板有误。";
    open.onclick=()=>{
        if (ready() && !$("avFormulaDialog")) editor([...fields.values()],table.formulas,preview,save);
    };
}

function editor(fields,formulas,preview,save) {
    const panel=document.createElement("dialog");
    panel.id="avFormulaDialog";
    panel.setAttribute("aria-labelledby","avFormulaHeading");
    panel.innerHTML=`<form>
        <h3 id="avFormulaHeading">数据库公式</h3>
        <label>编辑对象<select id="avFormulaField"></select></label>
        <label>字段名<input id="avFormulaName" maxlength="256" placeholder="例如：合计"></label>
        <p id="avFormulaHint"></p>
        <div class="row"><select id="avFormulaReference" aria-label="引用字段"></select>
            <button id="avFormulaInsert" type="button">插入引用</button></div>
        <textarea id="avFormulaSource" spellcheck="false" aria-label="模板源码" rows="5"></textarea>
        <details><summary>常用写法与限制</summary>
            <p>字段名不能有歧义。可插入字段 ID 引用，字段改名后仍有效。</p>
            <code>.action{printf "%.2f" (mulf .单价 .数量)}</code>
            <code>.action{if .完成}已完成.action{else}待办.action{end}</code>
            <code>.action{join "、" .标签}</code>
            <code>.action{if .日期}.action{date "2006-01-02" .日期}.action{end}</code>
            <p>只读取本行白名单字段。禁用查询、脚本、文件和网络调用。结果作为纯文本显示，模板上限 32 KiB。</p>
        </details>
        <div id="avFormulaResults" aria-live="polite"></div>
        <div id="avFormulaError" role="alert"></div>
        <div class="row"><button id="avFormulaCancel" type="button">取消</button>
            <button id="avFormulaPreview" type="button">预览</button>
            <button id="avFormulaSave" type="submit">保存公式</button></div>
    </form>`;
    document.body.append(panel);
    const get=key=>$("avFormula"+key);
    const field=get("Field"), name=get("Name"), hint=get("Hint"), reference=get("Reference"), source=get("Source");
    const form=panel.querySelector("form"), results=get("Results"), error=get("Error");
    const definitions=new Map(formulas.map(f=>[f.id,f]));
    const keys=new Map(fields.map(f=>[f.id,f]));
    field.add(new Option("＋ 新建公式字段",""));
    for (const k of fields) {
        if (supported.has(k.kind) || definitions.has(k.id)) {
            const option=new Option((k.kind==="template"?"公式 · ":"显示 · ")+(k.name||k.id),k.id);
            option.disabled=!!definitions.get(k.id)?.locked;
            field.add(option);
        }
    }
    let active="", original="";
    function dirty() {
        return source.value!==original || (!active && name.value.trim()!=="");
    }
    function change() {
        results.replaceChildren();
        error.textContent="";
        get("Save").disabled=!dirty();
    }
    function load() {
        active=field.value;
        const key=keys.get(active), definition=definitions.get(active);
        const display=key && key.kind!=="template";
        original=definition?.source||"";
        source.value=original;
        source.placeholder=".action{addf .餐饮 .服装}";
        name.parentElement.hidden=!!active;
        name.value="";
        reference.replaceChildren();
        for (const k of fields) if (supported.has(k.kind) && !(k.kind==="template" && k.id===active))
            reference.add(new Option(k.name||k.id,k.id));
        get("Insert").disabled=!reference.length;
        hint.textContent=display
            ?"显示模板只改变呈现，其他公式仍读取原值。清空后保存可恢复原来的显示。"
            :"公式按行计算，所有视图共用。源数据变化后会重新计算。";
        get("Save").textContent=active?"保存修改":"创建字段";
        change();
        error.textContent=definition?.error||"";
    }
    field.onchange=()=>{
        if (dirty() && !confirm("放弃当前公式草稿并切换字段？")) { field.value=active; return; }
        load();
    };
    get("Insert").onclick=()=>{
        const key=keys.get(reference.value);
        if (!key) return;
        source.setRangeText(fieldAction(key),source.selectionStart,source.selectionEnd,"end");
        source.focus();
        change();
    };
    name.oninput=source.oninput=change;
    const cancel=()=>{
        if (!form.inert && (!dirty() || confirm("放弃未保存的公式？"))) panel.close();
    };
    get("Cancel").onclick=cancel;
    panel.oncancel=event=>{event.preventDefault();cancel();};
    panel.onclose=()=>panel.remove();
    async function run(commit) {
        if (form.inert || (commit && !dirty())) return;
        const edit={field:active||null,name:name.value.trim(),source:source.value};
        results.replaceChildren();
        error.textContent=validDraft(active,name.value,source.value);
        if (error.textContent) return;
        form.inert=true;
        try {
            if (commit) { await save(edit);panel.close();return; }
            const {samples,total}=await preview(edit);
            const caption=document.createElement("small");
            caption.textContent=active && !edit.source.trim() && keys.get(active).kind!=="template"?
                "保存后恢复显示原值。":"已检查 "+total+" 行，展示前 "+samples.length+" 行（含筛选外的行）";
            results.append(caption);
            for (const [title,value] of samples) {
                const line=document.createElement("div");
                const key=document.createElement("span"), out=document.createElement("output");
                key.textContent=title||"无标题";
                out.textContent=value||"（空）";
                line.append(key,out);results.append(line);
            }
        } catch(reason) {error.textContent=String(reason);}
        finally {form.inert=false;}
    }
    get("Preview").onclick=()=>run(false);
    form.onsubmit=event=>{event.preventDefault();run(true);};
    load();
    panel.showModal();
}
