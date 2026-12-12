import {rowFeedback,rowManager} from "./av-rows.js";
import {reviewField} from "./av-field-change.js";
import {orderedViews,manageViews} from "./av-manage.js";
import {renameDatabase} from "./av-create.js";
import {drawVisual, visualControls} from "./av-visual.js";
import {choiceEditor} from "./av-choices.js";
import {dateEditor} from "./av-date.js";
import {galleryCover} from "./av-cover.js";
import {groupControls, groupRenderer} from "./av-groups.js";
import {filterControls} from "./av-filters.js";
import {optionControls} from "./av-options.js";
import {formulaControls, storedCell} from "./av-formula.js";
import {fieldControls} from "./av-fields.js";
import {rollupControls} from "./av-rollups.js";
import {relationButton} from "./av-relations.js";
const $ = id => document.getElementById(id);

// The active view belongs to this window. Reopening a database should not
// overwrite any SiYuan block's own view selection.
const selections = new Map();

export async function openTable(api, file) {
    const dialog = $("database");
    if (dialog.open) return;
    const selected = selections.get(file.id);
    let table;
    if (file.mapping) {
        const {view, gallery, layout} = file.mapping;
        table = await api(["kanban","calendar"].includes(layout) ? "visual_view" : gallery ? "gallery_view" : "table_view", {id:file.id, view});
    } else if (selected) {
        try {
            table = await api(selected.op, {id:file.id, view:selected.view});
        } catch {
            // A synchronized database may no longer contain the selected view.
            selections.delete(file.id);
        }
    }
    table ??= await api("table", {id:file.id});
    if (!table.gallery && !table.visual && !table.views.length) {
        const first = table.boards[0] || table.calendars[0];
        if (!table.galleries.length && first) table = await api("visual_view", {id:file.id,view:first.id});
        else if (table.galleries.length) table = await api("gallery_view", {id:file.id, view:table.galleries[0].id});
    }
    if (dialog.open) return;
    renderTable(api, file, table);
    dialog.showModal();
}

function galleryCard(row, columns, settings, values) {
    const card = document.createElement("article");
    card.className = "gallery-card";
    card.dataset.row = row.id;
    columns.forEach((column, index) => {
        const primary = column.kind === "block";
        const text = values[index];
        if (!text && !primary && !settings.show_empty) return;
        const field = document.createElement(primary ? "h4" : "div");
        const label = column.name || column.kind;
        field.setAttribute("aria-label", label);
        field.dataset.column = column.id;
        if (settings.full_rows.includes(column.id)) field.className = "gallery-full";
        if (settings.show_labels && !primary) {
            const caption = document.createElement("small");
            caption.textContent = label;
            field.append(caption);
        }
        const value = document.createElement("span");
        value.textContent = text || (primary ? "无标题" : "—");
        if (["select", "mSelect"].includes(column.kind)) value.className = "gallery-choice";
        field.append(value);
        card.append(field);
    });
    if (!card.children.length) card.textContent = "无可见字段";
    return card;
}

function renderTable(api, file, table, state = {}) {
    const dialog = $("database");
    const chooser = $("tableView");
    const name = $("tableViewName");
    const title = $("tableNewTitle");
    const error = $("tableError");
    const identity = {id:file.id, revision:table.revision};
    const versions=Object.fromEntries((table.filter_fields||[]).filter(f=>f.linked).map(f=>[f.id,f.linked.version]));
    const active = table.view;
    const rowNotice=$("tableRowNotice");
    rowNotice.hidden=true;
    rowNotice.textContent="";
    const visual = table.visual;
    const gallery = table.gallery || visual?.cards;
    // Browsing dates and month/week mode are local to this open editor.
    const calendars = state.calendars || new Map();
    const visualState = calendars.get(active) ?? {anchor:Date.now(), weekly:false};
    if (visual?.calendar) calendars.set(active,visualState);
    const flat = !!table.grouping && !gallery && !!state.flat;
    const grouped = !!table.grouping && !flat;
    if (!file.mapping) {
        if (active) selections.set(file.id, {view:active, op:visual ? "visual_view" : gallery ? "gallery_view" : "table_view"});
        else selections.delete(file.id);
    }
    const changes = new Map();
    let stale = false;
    let sort = table.columns.findIndex(c => c.id === state.sortKey);
    let direction = state.direction ?? 1;
    const collator = new Intl.Collator("zh-CN", {numeric: true});
    const cards = $("galleryCards");
    const sortField = $("gallerySort");
    const directionButton = $("galleryDirection");
    cards.hidden = $("galleryNotice").hidden = !gallery;
    cards.dataset.kind = visual?.kind || "";
    cards.setAttribute("aria-label", visual ? visual.name : "画廊卡片");
    $("galleryTools").hidden = !table.gallery;
    $("visualTools").hidden = true;
    $("visualTools").replaceChildren();
    dialog.classList.toggle("visual-open",!!visual);
    $("tableScroll").hidden = !!gallery;
    $("tableFooter").hidden = !!gallery || grouped;
    cards.replaceChildren();
    $("tableRows").replaceChildren();
    $("tableHeads").replaceChildren();
    sortField.onchange = directionButton.onclick = null;
    if (gallery) {
        cards.style.setProperty("--card-width", gallery.width + "px");
        cards.classList.toggle("compact", gallery.compact);
        $("galleryNotice").textContent = "画廊中不能直接编辑单元格。临时排序和关键词仅在当前窗口生效。";
        sortField.replaceChildren(new Option("视图原序", "-1"), ...table.columns.map((c, index) =>
            new Option(c.name || c.kind, String(index))));
        sortField.value = String(sort);
        directionButton.disabled = sort < 0;
        directionButton.textContent = direction === 1 ? "升序" : "降序";
        sortField.onchange = () => {
            sort = Number(sortField.value);
            directionButton.disabled = sort < 0;
            draw();
        };
        directionButton.onclick = () => {
            direction *= -1;
            directionButton.textContent = direction === 1 ? "升序" : "降序";
            draw();
        };
    }
    const nodes = table.rows.map(row => ({row, item:visual?.items[row.id], values:row.cells.map(cell => cell.text)}));
    function buildRow({row, values}) {
        if (gallery) {
            const card = galleryCard(row, table.columns, gallery, values);
            const cover = galleryCover(api, file, table, row);
            if (cover) card.prepend(cover);
            return card;
        }
        const tr = document.createElement("tr");
        tr.dataset.row = row.id;
        row.cells.forEach((cell, index) => {
            const td = tr.insertCell();
            if (grouped || !cell.editable) {
                td.textContent = cell.text;
                return;
            }
            const column = table.columns[index];
            cell = storedCell(cell,td);
            if (column.kind === "relation") {
                const cellKey = {field:column.id, row:row.id};
                td.append(relationButton(column,cell,ready,
                    query => api("relation_candidates", {...identity,...cellKey,...query}),
                    edit => saveSettings("set_table_relation", {...cellKey,...edit}, "关联")));
                return;
            }
            if (column.kind === "date" && cell.date) {
                const editor = dateEditor(column,cell,(next,label,changed) => {
                    if (changed) changes.set(editor,{row:row.id,column:column.id,text:JSON.stringify(next)});
                    else changes.delete(editor);
                    values[index] = label;
                    cell.draftStart = next.start;
                    $("tableSave").disabled = !changes.size;
                });
                td.append(editor);
                return;
            }
            if (column.kind === "select" || column.kind === "mSelect") {
                const selected = cell.selected ?? [];
                const choice = choiceEditor(column, {...cell, selected}, names => {
                    const text = JSON.stringify(names);
                    if (text === JSON.stringify(selected)) changes.delete(choice);
                    else changes.set(choice, {row:row.id, column:column.id, text});
                    values[index] = names.join("、");
                    choice.classList.toggle("modified",changes.has(choice));
                    $("tableSave").disabled = !changes.size;
                });
                td.append(choice);
                return;
            }
            const input = document.createElement("input");
            input.setAttribute("aria-label", column.name);
            if (column.kind === "checkbox") {
                input.type = "checkbox";
                input.checked = cell.text === "☑";
            } else input.value = cell.text;
            input.oninput = () => {
                const checkbox = column.kind === "checkbox";
                values[index] = checkbox ? (input.checked ? "☑" : "☐") : input.value;
                if (values[index] === cell.text) changes.delete(input);
                else changes.set(input, {row:row.id, column:column.id,
                    text:checkbox ? String(input.checked) : input.value});
                input.classList.toggle("modified", changes.has(input));
                $("tableSave").disabled = !changes.size;
            };
            td.append(input);
        });
        return tr;
    }
    if (!grouped && !visual) {
        const request=(row,operation)=>({view:active,row,operation,versions});
        const attach=rowManager({table,ready,run,manual:()=>sort<0&&!$("tableFilter").value,host:gallery?cards:$("tableRows"),
            preview:(row,operation)=>api("preview_row_change",{...identity,request:request(row,operation)}),
            commit:async(row,operation,plan)=>{
                const result=await api("apply_row_change",{...identity,request:request(row,operation),token:plan.token});
                const removed=operation.kind==="remove";
                await refreshRows(viewState(flat),removed?[]:[result.row],removed?"已移除独立行":operation.kind==="copy"?"已复制独立行":"已调整当前视图的行序");
            }});
        for (const node of nodes) {
            node.element=buildRow(node);
            attach?.(node.element);
        }
    }
    const drawGroups = grouped && !visual && groupRenderer(table, nodes, buildRow, (group, folded) =>
        updateGroup("fold_table_group", {group, folded}), draw);
    function draw() {
        const term = $("tableFilter").value.toLocaleLowerCase();
        const matches = row => !term || row.item?.title.toLocaleLowerCase().includes(term) || row.values.some(v => v.toLocaleLowerCase().includes(term));
        let compare;
        if (sort !== -1) {
            const date = table.columns[sort].kind === "date";
            const start = cell => cell.draftStart === undefined ? cell.date?.start : cell.draftStart;
            const numeric = ["number", "rollup"].includes(table.columns[sort].kind);
            compare = (a,b) => {
                const left = a.values[sort], right = b.values[sort];
                if (!left || !right) return Number(!left) - Number(!right);
                if (date) {
                    const x = start(a.row.cells[sort]), y = start(b.row.cells[sort]);
                    if (x == null || y == null) return Number(x == null) - Number(y == null);
                    return direction * (x - y);
                }
                if (numeric && Number.isFinite(+left) && Number.isFinite(+right)) return direction * (+left - +right);
                return direction * collator.compare(left, right);
            };
        }
        const host = gallery ? cards : $("tableRows");
        let count;
        if (visual) {
            count = drawVisual({table,host,cards:nodes.filter(matches),buildRow,ready,
                save:saveSettings,state:visualState,draw});
        } else if (drawGroups) {
            const result = drawGroups(term, matches, compare);
            host.replaceChildren(result.elements);
            count = result.count;
        } else {
            const visible = nodes.filter(matches);
            if (compare) visible.sort(compare);
            host.replaceChildren(...visible.map(row => row.element));
            count = visible.length;
        }
        $("tableCount").textContent = count + " / " + nodes.length + (gallery ? " 张卡片" : " 行");
    }
    if (!gallery) $("tableHeads").replaceChildren(...table.columns.map((col, index) => {
        const th = document.createElement("th");
        if (index === sort) th.setAttribute("aria-sort", direction > 0 ? "ascending" : "descending");
        const button = document.createElement("button");
        button.textContent = col.name || col.kind;
        button.title = col.kind;
        button.onclick = () => {
            direction = sort === index ? -direction : 1;
            sort = index;
            for (const header of $("tableHeads").children) header.removeAttribute("aria-sort");
            th.setAttribute("aria-sort", direction > 0 ? "ascending" : "descending");
            draw();
        };
        th.append(button);
        return th;
    }));
    $("tableName").textContent = table.name || "未命名数据库";
    for (const button of $("reader").querySelectorAll("button[data-av-file]")) {
        if (button.dataset.avFile===String(file.id)) button.textContent = (table.name||"打开数据库")+" ↗";
    }
    $("tableFilter").placeholder = "临时筛选关键词";
    $("tableFilter").value = state.filter ?? "";
    $("tableFilter").oninput = draw;
    error.textContent = "";
    name.value = title.value = "";
    $("tableAddForm").hidden = !!visual || grouped || !(active?table.row_actions?.add:table.can_add_row);
    title.placeholder=table.has_filters?"独立行标题 · 其他字段按筛选填充":"新增独立行的标题";
    $("tableViewTools").hidden = !table.views.length && !table.galleries.length && !table.boards.length && !table.calendars.length && !table.can_add_view;
    name.parentElement.hidden = $("tableRenameView").hidden = $("tableAddView").hidden = !!gallery;
    $("tableRenameView").disabled = !active || !!gallery;
    $("tableAddView").disabled = !table.can_add_view || !!gallery;
    const visible = file.mapping?.visible && new Set(file.mapping.visible);
    const shown = view => !visible || visible.has(view.id) || view.id === active;
    const views=orderedViews(table).filter(shown);
    const suffix={table:"",gallery:" · 画廊",kanban:" · 看板",calendar:" · 日历"};
    chooser.replaceChildren(...views.map(v=>new Option((v.name||"未命名视图")+suffix[v.type],v.id)));
    const manage=$("manageViewOpen");
    manage.hidden=!active || !table.can_add_view || !!file.mapping&&!file.remember;
    manage.onclick=()=>{
        if(!ready())return;
        const context=file.context?{note:file.context.id,revision:file.context.revision,block:file.context.block}:null;
        const request=action=>({view:active,context,action});
        manageViews(views, active, !!context,
            action=>api("preview_view_change",{...identity,request:request(action)}),
            async (action,token)=>{
                if(!ready())throw Error(error.textContent||"请稍后重试。");
                dialog.inert=true;
                try {
                    const result=await api("apply_view_change",{...identity,request:request(action),token});
                    try {
                        if(result.mapping){
                            Object.assign(file.mapping,result.mapping);
                            if(result.impacts.some(item=>item.note===context.note))file.context.revision++;
                        }
                        const op=["kanban","calendar"].includes(result.next_layout)?"visual_view":
                            result.next_layout==="gallery"?"gallery_view":"table_view";
                        const updated=await api(op,{id:file.id,view:result.next});
                        const state=result.next===active?viewState(flat):{calendars};
                        renderTable(api,file,updated,state);
                    } catch(reason){
                        stale=true;
                        error.textContent="视图已保存，请关闭后重新打开。"+String(reason);
                    }
                } finally { dialog.inert=false; }
            });
    };
    const remember = $("tableRemember");
    remember.hidden = !file.remember || !active;
    remember.disabled = Boolean(file.mapping?.explicit && active === file.mapping.view);
    remember.textContent = remember.disabled ? "此块默认视图" : "设为此块默认视图";
    remember.onclick = () => {
        if (!file.remember || !active) return;
        if (hasDraft()) {
            error.textContent = "请先完成当前修改，再保存默认视图。";
            return;
        }
        run(async () => {
            await file.remember(active, table.revision);
            Object.assign(file.mapping, {view:active, gallery:Boolean(table.gallery), layout:visual?.kind || (gallery?"gallery":"table"), explicit:true});
            remember.textContent = "此块默认视图";
            remember.disabled = true;
        });
    };
    chooser.value = active;
    chooser.disabled = !chooser.options.length;

    async function run(operation) {
        if (dialog.inert) return;
        dialog.inert = true;
        error.textContent = "";
        try {
            await operation();
        } catch (e) {
            error.textContent = String(e);
        } finally {
            dialog.inert = false;
        }
    }
    async function reload(view, state, forceVisual=false) {
        const isVisual = forceVisual || [...table.boards,...table.calendars].some(v => v.id===view);
        const operation = isVisual ? "visual_view" : table.galleries.some(v => v.id === view) ? "gallery_view" : "table_view";
        const current = view ? await api(operation, {id:file.id, view})
                             : await api("table", {id:file.id});
        renderTable(api, file, current, {...state,calendars});
        return current;
    }
    function feedback(current,ids,message){
        const rendered=new Map([...dialog.querySelectorAll("[data-row]")].map(e=>[e.dataset.row,e]));
        let note=rowFeedback(current,ids,message);
        const changed=new Set(ids);
        if(ids.length&&ids.every(id=>!rendered.has(id))&&current.rows.some(row=>changed.has(row.id)))
            note+=" 受临时关键词、折叠分组或日期范围影响，当前未显示。";
        rowNotice.textContent=note;
        rowNotice.hidden=false;
        if(ids.length===1)rendered.get(ids[0])?.scrollIntoView({block:"nearest"});
    }
    async function refreshRows(state,ids,message){
        try{feedback(await reload(active,state),ids,message);}
        catch(reason){stale=true;error.textContent=message+"，重新加载失败，请关闭后重开。"+String(reason);
            $("tableAddForm").hidden=true;$("tableSave").disabled=true;}
    }
    function hasDraft() {
        return changes.size || name.value.trim() || title.value.trim();
    }
    function viewState(flat = false) {
        return {calendars,filter:$("tableFilter").value, sortKey:table.columns[sort]?.id, direction, flat};
    }
    function ready() {
        if (dialog.inert) return false;
        if (stale) {
            error.textContent = "数据已保存，请重新打开视图后再编辑。";
            return false;
        }
        if (hasDraft()) {
            error.textContent = "请先保存单元格修改，并完成或清空视图名称和新行标题。";
            return false;
        }
        error.textContent = "";
        return true;
    }
    async function saveSettings(operation, payload, label) {
        if (!ready()) throw Error(error.textContent || "请稍后重试。");
        dialog.inert = true;
        try {
            const scroller = gallery ? cards : $("tableScroll");
            const top = scroller.scrollTop, left = scroller.scrollLeft;
            const scoped=operation==="save_table"||operation==="add_visual_card";
            const result = await api(operation, {...identity,...(scoped?{view:active,versions}:{}), ...payload});
            try {
                if (operation==="configure_visual") {
                    await reload(result, payload.view ? viewState(flat) : undefined, true);
                    if (!payload.view) { cards.scrollTo(0,0); return; }
                } else {
                    const next = viewState(flat);
                    const fresh=await reload(active,next);
                    if(operation==="add_visual_card")feedback(fresh,[result],"已添加独立卡片");
                    if(operation==="save_table")feedback(fresh,payload.edits.map(e=>e.row),"已保存修改");
                    if(operation==="set_table_relation")feedback(fresh,[payload.row],"已保存关联");
                }
                scroller.scrollTop = top;
                scroller.scrollLeft = left;
                if (operation==="add_visual_card" || operation==="move_board_card") {
                    const group = payload.edit?.to ?? payload.card?.group;
                    const row = payload.edit?.row ?? result;
                    const target = [...scroller.querySelectorAll("[data-row]")].find(node =>
                        node.dataset.row===row && (!group || node.closest("[data-group]")?.dataset.group===group));
                    target?.scrollIntoView({block:"nearest",inline:"nearest"});
                }
            } catch (reason) {
                stale = true;
                $("tableFilterOpen").disabled = true;
                $("tableOptionsOpen").disabled = true;
                $("tableRollupOpen").disabled = true;
                $("tableFieldsOpen").disabled = true;
                $("tableFormulaOpen").disabled = true;
                error.textContent = label + "已保存，请重新打开视图。" + String(reason);
            }
        } finally {
            dialog.inert = false;
        }
    }
    filterControls(table, ready, filters => saveSettings("set_table_filters", {view:active,filters,versions}, "筛选"),
        filters=>api("preview_table_filters",{...identity,view:active,filters,versions}));
    $("tableRenameDatabase").onclick=()=>{
        if (ready()) renameDatabase(table.name,name=>saveSettings("rename_database",{name},"数据库名称"));
    };
    formulaControls(table, ready,
        edit => api("preview_table_formula",{...identity,view:active,edit}),
        edit => saveSettings("set_table_formula",{view:active,edit},"公式"));
    function review(field,old,done,types) {
        reviewField(field,old,request=>api("preview_field_change",{...identity,request}),
            (request,token)=>saveSettings("apply_field_change",{request,token},old===undefined?"字段":"选项"),done,types);
    }
    fieldControls(table, ready, relation => api("field_targets",{...identity, relation}),
        edit => saveSettings("edit_table_fields", {view:active, edit}, "字段"),review);
    rollupControls(table, ready, payload => saveSettings("set_table_rollup", payload, "汇总方式"));
    optionControls(table, ready, (field,edit) => saveSettings("edit_table_option", {field,edit}, "选项"),review);
    function updateGroup(operation, args) {
        if (!ready()) return;
        if (!operation) {
            renderTable(api, file, table, viewState(!flat));
            return;
        }
        run(async () => {
            const scroller = gallery ? cards : $("tableScroll");
            const top = scroller.scrollTop;
            await api(operation, {...identity,view:active,...args});
            try {
                await reload(active, viewState());
                scroller.scrollTop = top;
            } catch (reason) {
                error.textContent = "分组设置已保存，请重新打开视图。" + String(reason);
            }
        });
    }
    groupControls(table, flat,
        (field, hide_empty) => updateGroup("set_table_group", {field,hide_empty}),
        () => updateGroup());
    if (visual) {
        $("tableGroupTools").hidden = true;
        $("tableGroupNotice").hidden = true;
    }
    visualControls(table, ready, saveSettings);
    chooser.onchange = () => {
        const next = chooser.value;
        // Keep the displayed selection consistent if a read fails or is blocked.
        chooser.value = active;
        if (next === active) return;
        if (hasDraft()) {
            error.textContent = "请先保存单元格修改，并完成或清空视图名称和新行标题。";
            return;
        }
        run(() => reload(next));
    };
    function writeView(create) {
        if (gallery) return;
        if (changes.size) {
            error.textContent = "请先保存单元格修改，再操作视图。";
            return;
        }
        const label = name.value.trim();
        if (!label) {
            error.textContent = "请输入视图名称。";
            name.focus();
            return;
        }
        run(async () => {
            const rowDraft = title.value;
            let view = active;
            if (create) {
                view = await api("add_table_view", {...identity, name:label});
            } else {
                await api("rename_table_view", {...identity, view, name:label});
            }
            name.value = "";
            await reload(view, !create && flat ? viewState(true) : undefined);
            title.value = rowDraft;
        });
    }
    $("tableAddView").onclick = () => writeView(true);
    $("tableRenameView").onclick = () => writeView(false);
    $("tableAddForm").onsubmit = event => {
        event.preventDefault();
        if (visual||grouped||stale||$("tableAddForm").hidden) return;
        if (changes.size) {
            error.textContent = "请先保存单元格修改，再添加新行。";
            return;
        }
        run(async () => {
            const viewDraft = name.value;
            const row = await api("add_table_row", {...identity,view:active,versions,title:title.value});
            title.value = "";
            await refreshRows(viewState(flat),[row],"已添加独立行");
            name.value = viewDraft;
        });
    };
    $("tableSave").disabled = true;
    $("tableSave").onclick = () => run(async () => {
        const edits=[...changes.values()];
        await api("save_table", {...identity,view:active,versions,edits});
        changes.clear();
        $("tableSave").disabled = true;
        const filtered = table.has_filters && !table.filter_error;
        const recalculate = table.formulas.length>0;
        if (flat || filtered || recalculate || hasDraft()) {
            const rowDraft = title.value, viewDraft = name.value;
            await refreshRows(flat || filtered || recalculate ? viewState(flat && !!hasDraft()) : undefined,edits.map(e=>e.row),"已保存修改");
            title.value = rowDraft;
            name.value = viewDraft;
        } else {
            dialog.close();
        }
    });
    $("tableClose").onclick = () => {
        if (!dialog.inert && (!hasDraft() || confirm("放弃尚未保存的单元格、视图名称或新行标题？"))) dialog.close();
    };
    dialog.oncancel = event => {
        event.preventDefault();
        $("tableClose").click();
    };
    draw();
}
