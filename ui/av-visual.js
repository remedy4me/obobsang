import {storedCell} from "./av-formula.js";
import {dateEditor} from "./av-date.js";
import {palette} from "./av-options.js";
import {choiceEditor} from "./av-choices.js";
import {dayKey,grid,bucket,shiftDate,month,plusDays} from "./av-calendar-days.js";
import {localDateInput} from "./av-date-input.js";
import {dragHandle} from "./av-drag.js";
import {$,weekdays,popup} from "./av-view-settings.js";
export {visualControls} from "./av-view-settings.js";

function element(tag,cls,label) {
    const el = document.createElement(tag);
    el.className = cls;
    if (label!=null) el.textContent = label;
    return el;
}
function button(cls,label,op) {
    const btn = element("button",cls,label);
    btn.type = "button";
    btn.onclick = op;
    return btn;
}
function tone(el,color) {
    el.style.setProperty("--tone",palette[Number(color)-1] || "var(--accent)");
}
function addCard({ready,save,table,state},target,title) {
    if (!ready()) return;
    const ui = popup("添加卡片 · "+title,"添加");
    const name = ui.input("标题","Title","");
    name.required = true;
    name.autofocus = true;
    ui.show(async ()=>{
        const key = dayKey(target.day);
        const expand = key && !state.expanded.has(key);
        if (expand) state.expanded.add(key);
        try {
            await save("add_visual_card",{view:table.view,title:name.value.trim(),card:target},"卡片");
        } catch (reason) {
            if (expand) state.expanded.delete(key);
            throw reason;
        }
    });
}
async function perform(op) {
    try { await op(); } catch (reason) { $("tableError").textContent = String(reason); }
}
function label(group) { return group.empty?"未设置":group.label; }
function moveBoard(ctx,node,from,to,after) {
    const {table,save} = ctx;
    if (to!==from && to.rows.includes(node.row.id)) throw Error("该卡片已在目标列中。");
    if (to!==from && to.empty && table.fields.some(f=>f.id===table.grouping.field && f.kind==="mSelect") &&
        !confirm("移到未设置列将清空此字段的所有选项，继续吗？")) return;
    return save("move_board_card",{view:table.view,edit:{
        row:node.row.id,from:from.id,to:to.id,after
    }},"移动");
}

function dateText(date) {
    if (date?.start==null) return "";
    const fmt = ms => localDateInput(ms,date.date_only).replace("T"," ");
    return fmt(date.start)+(date.end==null?"":" → "+fmt(date.end));
}
function editCard(ctx,node,source) {
    const {table,save,ready} = ctx;
    if (!ready()) return;
    const {row,item} = node;
    const ui = popup(item.title||"无标题","保存修改");
    const changes = new Map();
    const {visual} = table;
    const field = visual.calendar?.date;
    let move;
    function change(column,text,changed) {
        if (changed) changes.set(column,{column,row:row.id,text});
        else changes.delete(column);
        ui.apply.disabled = !changes.size;
        if (move) move.disabled = !!changes.size;
    }
    function add(column,cell) {
        let input;
        const id = column.id;
        if (cell.editable && visual.can_edit && column.kind!=="relation") cell=storedCell(cell,ui.fields);
        const update = (value,changed) => change(id, JSON.stringify(value), changed);
        if (!visual.can_edit || !cell.editable || column.kind==="relation") {
            input = element("span","visual-read",cell.text||"—");
        } else if (column.kind==="date" && cell.date) {
            input = dateEditor(column,cell,(value,_,changed)=>update(value,changed));
        } else if (["select","mSelect"].includes(column.kind)) {
            const selected = cell.selected ?? [];
            input = choiceEditor(column,{...cell,selected},value=>update(value,JSON.stringify(value)!==JSON.stringify(selected)));
        } else {
            input = document.createElement(cell.text.includes("\n") ? "textarea" : "input");
            if (column.kind==="checkbox") {
                input.type = "checkbox";
                input.checked = cell.text==="☑";
                input.oninput = () => change(id,String(input.checked),input.checked!==(cell.text==="☑"));
            } else {
                input.value = cell.text;
                input.oninput = () => change(id,input.value,input.value!==cell.text);
            }
        }
        input.dataset.column = id;
        ui.add(column.name||column.kind,input);
    }
    table.columns.forEach((column,i)=>add(column,row.cells[i]));
    if (field && item.date && !table.columns.some(c=>c.id===field)) {
        const column = table.fields.find(f=>f.id===field);
        if (column) add(column,{editable:item.date_editable,date:item.date,text:dateText(item.date)});
    }
    if (visual.can_move && source?.id && !source.folded) {
        const dests = table.grouping.groups.filter(g=>g.id && !g.folded && !g.hidden && (g===source || !g.rows.includes(row.id)));
        const target = ui.choose("移到列","Destination",dests.map(g=>[g.id,label(g)]),source.id);
        const position = ui.choose("放在","Position",[]);
        const dest = () => dests[target.selectedIndex];
        target.onchange = () => {
            position.replaceChildren(new Option("列首",""));
            for (const id of dest().rows) if (id!==row.id)
                position.add(new Option((visual.items[id].title||"无标题")+" 之后",id));
            position.selectedIndex = position.length-1;
        };
        target.onchange();
        move = button("av-move","移动卡片",()=>ui.submit(()=>moveBoard(ctx,node,source,dest(),position.value)));
        move.id = "visualMove";
        ui.fields.append(move);
    }
    ui.apply.disabled = true;
    ui.panel.dirty = () => changes.size;
    ui.show(()=>save("save_table",{edits:[...changes.values()]},"卡片"));
}

function board(ctx) {
    const {host,cards,table,buildRow,save} = ctx;
    const {grouping,visual} = table;
    if (!grouping) {
        const lane = element("div","av-lane");
        lane.append(element("p","",table.group_error || "请在视图设置中选择分组字段。"));
        host.append(lane);
        for (const node of cards) lane.append(buildRow(node));
        return cards.length;
    }
    const nodes = new Map(cards.map(n=>[n.row.id,n]));
    const colors = table.option_fields.find(f=>f.id===grouping.field)?.options || [];
    const tones = new Map(colors.map(o=>[o.name,o.color]));
    const shown = new Set();
    const groups = new Map(grouping.groups.map(g=>[g.id,g]));
    for (const group of grouping.groups) {
        if (group.hidden) continue;
        const lane = element("div","av-lane");
        tone(lane,tones.get(group.label));
        lane.classList.toggle("av-tint",visual.fill);
        lane.classList.toggle("folded",group.folded);
        lane.dataset.group = group.id;
        const header = element("div","av-lane-title");
        const fold = button("av-fold",group.folded?"▸":"▾",()=>perform(()=>save("fold_table_group",{
            view:table.view,group:group.id,folded:!group.folded
        },"分组")));
        fold.setAttribute("aria-expanded",String(!group.folded));
        fold.setAttribute("aria-label",(group.folded?"展开":"折叠")+label(group));
        fold.disabled = !visual.can_edit || !group.id;
        const rows = group.rows.filter(id=>nodes.has(id));
        header.append(fold,element("strong","",label(group)),element("span","av-count",rows.length));
        if (visual.can_add && group.id && !group.folded) {
            const add = button("av-add","＋",()=>addCard(ctx,{kind:"kanban",group:group.id},label(group)));
            add.setAttribute("aria-label","添加卡片到"+label(group));
            header.append(add);
        }
        lane.append(header);
        host.append(lane);
        for (const id of rows) {
            shown.add(id);
            if (group.folded) continue;
            const node = nodes.get(id);
            const card = buildRow(node);
            if (node.item.color) {
                card.classList.add("av-colored");
                tone(card,node.item.color);
            }
            card.setAttribute("role","button");
            card.tabIndex = 0;
            const open = () => editCard(ctx,node,group);
            card.onclick = e=>{if (!e.target.closest(".av-grip")) open();};
            card.onkeydown = e=>{ if (e.key==="Enter" || e.key===" ") {e.preventDefault(); open();} };
            if (visual.can_move && group.id) card.prepend(dragHandle(node.item.title,host,card,
                ".av-lane:not(.folded)",(target,after)=>perform(()=>moveBoard(ctx,node,group,groups.get(target.dataset.group),after))));
            lane.append(card);
        }
    }
    if (!host.children.length) host.append(element("p","","当前没有可见列，请在视图设置中显示空组。"));
    return shown.size;
}

function eventCard(ctx,node,day) {
    const {host,table,save} = ctx;
    const cal = table.visual.calendar;
    const {title,date,date_editable,color} = node.item;
    const chip = element("div","av-event");
    tone(chip,color);
    chip.dataset.row = node.row.id;
    const open = button("av-event-open","",()=>editCard(ctx,node));
    open.title = [dateText(date),title].filter(Boolean).join(" · ");
    const stamp = date?.start==null ? "" : dayKey(date.start)!==dayKey(day) ? "↳ " :
        date.date_only ? "" : localDateInput(date.start,false).slice(11)+" ";
    open.append(element("b","",stamp+(title||"无标题")));
    node.values.forEach((text,i)=>{
        const column = table.columns[i];
        if (text && column.kind!=="block" && column.id!==cal.date) {
            open.append(element("small","",(cal.labels?column.name+" · ":"")+text));
        }
    });
    if (date_editable && date) chip.append(dragHandle(title,host,chip,".av-day",target=>perform(()=>{
        const moved = Number(target.dataset.day);
        if (day===moved) return;
        const value = shiftDate(date,day,moved);
        const edits = [{column:cal.date,row:node.row.id,text:JSON.stringify(value)}];
        return save("save_table",{edits},"日期");
    })));
    chip.append(open);
    return chip;
}

function calendar(ctx) {
    const {table,state,draw,host,cards} = ctx;
    const {calendar:cal,can_add} = table.visual;
    const tools = $("visualTools");
    const days = grid(state.anchor,cal.week_start,state.weekly);
    const {buckets,undated} = bucket(days,cards);
    const navigate = value => {
        if (!dayKey(value)) return;
        state.anchor = value;
        state.expanded = new Set();
        draw();
        host.scrollTo(0,0);
    };
    const next = delta=>navigate(state.weekly?plusDays(state.anchor,delta*7):month(state.anchor,delta));
    const jump = element("input","av-jump");
    jump.type = "date";
    jump.value = dayKey(state.anchor);
    jump.setAttribute("aria-label","跳转至日期");
    jump.onchange = ()=>navigate(+new Date(jump.value+"T12:00"));
    const toggle = button("av-week",state.weekly?"切到月视图":"切到周视图",()=>{
        state.weekly = !state.weekly;
        navigate(state.anchor);
    });
    const prev = button("av-prev","‹",()=>next(-1));
    prev.setAttribute("aria-label",state.weekly?"上一周":"上个月");
    const following = button("av-next","›",()=>next(1));
    following.setAttribute("aria-label",state.weekly?"下一周":"下个月");
    tools.hidden = false;
    tools.replaceChildren(prev,jump,following,button("av-today","今天",()=>navigate(Date.now())),toggle,
        element("small","",Intl.DateTimeFormat().resolvedOptions().timeZone||"本地时间"));
    if (!cal.available) {
        tools.hidden = true;
        host.append(element("p","","日期字段未设置或暂不支持，请在视图设置中选择普通日期字段。"));
        return 0;
    }
    const body = element("div","av-calendar");
    host.append(body);
    for (const day of days.slice(0,7)) body.append(element("div","av-weekday","星期"+weekdays[new Date(day).getDay()]));
    const today = dayKey(Date.now());
    const active = dayKey(state.anchor).slice(0,7);
    const shown = new Set();
    state.expanded ??= new Set();
    days.forEach((day,i)=>{
        const cell = element("div","av-day");
        cell.dataset.day = day;
        const key = dayKey(day);
        cell.dataset.date = key;
        cell.classList.toggle("is-today",key===today);
        cell.classList.toggle("out-month",!state.weekly && !key.startsWith(active));
        const date = new Date(day);
        const heading = element("div","av-day-title");
        heading.append(element("span","",date.getDate()===1?date.getMonth()+1+"月1日":date.getDate()));
        if (can_add && day && key) {
            const add = button("av-add","＋",()=>addCard(ctx,{kind:"calendar",day},key));
            add.setAttribute("aria-label",key+" 添加卡片");
            heading.append(add);
        }
        cell.append(heading);
        const rows = buckets[i];
        const limit = cal.row_limit===-1 ? Infinity : cal.row_limit||3;
        for (const node of rows) shown.add(node.row.id);
        const expanded = state.expanded.has(key);
        for (const node of expanded?rows:rows.slice(0,limit)) cell.append(eventCard(ctx,node,day));
        if (rows.length>limit) cell.append(button("av-more",expanded?"收起":"另有 "+(rows.length-limit)+" 项",()=>{
            if (expanded) state.expanded.delete(key); else state.expanded.add(key);
            draw();
        }));
        body.append(cell);
    });
    if (undated.length && !cal.computed && table.fields.find(f=>f.id===cal.date)?.kind!=="created" &&
        table.fields.find(f=>f.id===cal.date)?.kind!=="updated") {
        const unassigned = element("details","av-undated");
        unassigned.open = !!state.undated;
        unassigned.append(element("summary","","未安排日期 · "+undated.length));
        const list = element("div","av-unscheduled");
        unassigned.append(list);
        unassigned.ontoggle = () => {
            state.undated = unassigned.open;
            if (unassigned.open && !list.children.length)
                for (const node of undated) list.append(eventCard(ctx,node,null));
        };
        host.prepend(unassigned);
    }
    return shown.size;
}

export function drawVisual(ctx) {
    const {host,table} = ctx;
    host.replaceChildren();
    const boardView = table.visual.kind==="kanban";
    const tips = boardView ? "点击卡片编辑，拖动 ⠿ 可移动或调整顺序。" : "点击事件编辑，拖动 ⠿ 可更改日期。计数按当前日期范围去重。";
    $("galleryNotice").textContent = !table.visual.can_edit ? "此视图暂时只读。" :
        boardView && !table.visual.can_move ? "当前排序或分组不支持拖动。点击卡片可编辑。" : tips;
    if (table.visual.calendar?.computed) $("galleryNotice").textContent = "当前日期由显示模板计算。可编辑卡片中的源数据，日期本身不可拖动。";
    if (table.visual.color_warning) $("galleryNotice").textContent += "部分条件颜色暂不支持，已保留配置并使用默认配色。";
    return boardView ? board(ctx) : calendar(ctx);
}
