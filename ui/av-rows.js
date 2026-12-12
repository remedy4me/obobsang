// Row identity and the list used for drops are local to this render.
export function rowFeedback(table,ids,action){
    const retained=new Set(table.rows.map(item=>item.id));
    const hidden=new Set(ids.filter(id=>!retained.has(id))).size;
    if(table.filter_error)return action+"，当前视图的筛选无法应用。";
    if(!hidden)return action+"。";
    return action+"，"+hidden+" 行不符合当前视图筛选，已隐藏。可切换视图或调整筛选查看。";
}

export function anchor(visible,row,over,below){
    if(row===over||!visible.includes(row)||!visible.includes(over))return null;
    const remaining=visible.filter(id=>id!==row);
    const at=remaining.indexOf(over)+Number(below);
    if(at===visible.indexOf(row))return null;
    return remaining[at-1]??"";
}

function make(tag,css,text){
    const el=document.createElement(tag);
    el.className=css;
    if(text)el.textContent=text;
    return el;
}

export function rowManager({table,ready,run,preview,commit,manual,host}){
    if(!table.row_actions?.manage)return;
    let drag=null,indicator=null;
    const visible=()=>[...host.children].map(el=>el.dataset.row).filter(Boolean);
    const canMove=()=>table.row_actions.reorder&&manual();
    function reset(){
        indicator?.removeAttribute("data-drop");
        indicator=null;
        drag=null;
    }
    function open(node){
        if(!ready()||document.getElementById("avRowDialog"))return;
        const row=node.dataset.row;
        const current=visible(),index=current.indexOf(row);
        if(index<0)return;
        const dialog=make("dialog","av-row-dialog");
        dialog.id="avRowDialog";
        dialog.setAttribute("aria-labelledby","avRowTitle");
        const title=make("h3","","行操作");
        title.id="avRowTitle";
        const note=make("p","","移动只影响当前视图，复制或移除会影响所有视图，包含隐藏字段。");
        const error=make("div","av-row-error");
        error.setAttribute("role","alert");
        const controls=make("div","row");
        const cancel=make("button","","取消");
        cancel.id="avRowCancel";
        cancel.onclick=()=>dialog.close();
        dialog.onclose=()=>dialog.remove();
        dialog.oncancel=e=>{if(dialog.inert)e.preventDefault();};
        function button(id,label,action){
            const control=make("button","",label);
            control.id="avRow"+id;
            control.onclick=async()=>{
                if(dialog.inert)return;
                error.textContent="";
                dialog.inert=true;
                try{
                    await action();
                }catch(reason){error.textContent=String(reason);}
                finally{dialog.inert=false;}
            };
            return control;
        }
        async function apply(operation,plan){
            await commit(row,operation,plan??await preview(row,operation));
            dialog.close();
        }
        const up=button("Up","上移",()=>apply({kind:"move",after:current[index-2]??""}));
        const down=button("Down","下移",()=>apply({kind:"move",after:current[index+1]}));
        up.disabled=!canMove()||index===0;
        down.disabled=!canMove()||index===current.length-1;
        if(!canMove())note.textContent+=" 手动排序需先取消排序和临时搜索。";
        const copy=button("Copy","复制独立行",()=>apply({kind:"copy"}));
        const remove=button("Remove","移除…",async()=>{
            const operation={kind:"remove"},plan=await preview(row,operation);
            title.textContent="确认移除独立行";
            note.textContent="「"+(plan.title||"未命名")+"」会从 "+plan.views+" 个视图中移除，连同 "+plan.cells+" 个单元格。此操作不能通过文档撤销恢复。";
            controls.replaceChildren(button("Confirm","确认移除",()=>apply(operation,plan)),cancel);
            cancel.focus();
        });
        controls.append(up,down,copy,remove,cancel);
        dialog.append(title,note,error,controls);
        document.body.append(dialog);
        dialog.showModal();
    }
    return node=>{
        const cell=node.tagName==="TR"?node.cells[0]:node;
        if(!cell)return;
        const handle=make("button","av-row-handle");
        handle.type="button";
        handle.setAttribute("aria-label","行操作");
        handle.setAttribute("aria-haspopup","dialog");
        handle.title="行操作 · 拖动调整顺序";
        handle.onclick=e=>{e.stopPropagation();open(node);};
        handle.draggable=true;
        handle.ondragstart=e=>{
            if(!ready()||!canMove()){e.preventDefault();return;}
            drag=node.dataset.row;
            e.dataTransfer.setData("text/plain","");
            e.dataTransfer.effectAllowed="move";
        };
        handle.ondragend=reset;
        const below=e=>{
            const bounds=node.getBoundingClientRect();
            return table.gallery?e.clientX>=bounds.left+bounds.width/2:e.clientY>=bounds.top+bounds.height/2;
        };
        node.ondragover=e=>{
            if(!drag||!canMove())return;
            e.preventDefault();
            indicator?.removeAttribute("data-drop");
            indicator=node;
            indicator.dataset.drop=below(e)?"after":"before";
        };
        node.ondrop=e=>{
            if(!drag)return;
            e.preventDefault();
            const row=drag,after=anchor(visible(),row,node.dataset.row,below(e));
            reset();
            if(after===null||!canMove()||!ready())return;
            const op={kind:"move",after};
            run(async()=>commit(row,op,await preview(row,op)));
        };
        cell.classList.add("av-row-host");
        cell.append(handle);
    };
}
