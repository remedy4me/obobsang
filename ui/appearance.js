import {space} from "./spaces.js";
import {highlightCode} from "./code-highlight.js";
import {modes,sliders,codeChoices,paletteChoices,selected,normalize,importTheme,forget,render} from "./theme-library.js";

const key="obobsang.appearance.v1"+(space.current.id==="default"?"":"."+space.current.id);
const root=document.documentElement;
const system=matchMedia("(prefers-color-scheme: dark)");
const channel=new BroadcastChannel("obobsang-appearance-"+space.channel);
let dialog=null;
const scheme=s=>s.mode==="system"?(system.matches?"dark":"light"):s.mode;
function read(){
    let raw=null;
    try{
        raw=localStorage.getItem(key);
        const data=JSON.parse(raw);
        return {raw,state:normalize(data),last:data?.previous?normalize(data.previous):null};
    }catch{
        return {raw,state:normalize(),last:null,error:true};
    }
}
function refresh(){
    const state=read().state;
    render(root,state,scheme(state));
}
function sync(){
    if(dialog)dialog.sync();
    else refresh();
}
refresh();
system.addEventListener("change",()=>dialog?dialog.update():refresh());
channel.onmessage=sync;
window.addEventListener("storage",e=>{if(e.key===key || e.key===null)sync();});

function el(tag,id,text){
    const n=document.createElement(tag);
    if(id)n.id=id;
    if(text)n.textContent=text;
    return n;
}
function button(id,text){
    const b=el("button",id,text);
    b.type="button";
    return b;
}
function options(control,items){
    control.replaceChildren();
    for(const [key,label] of Object.entries(items))control.add(new Option(label,key));
}
function api(op,args){
    return window.__TAURI__.core.invoke("dispatch",{action:{op,...args}});
}

export function openAppearance(){
    if(dialog)return;
    let original=read();
    let draft=normalize(original.state), previous=original.last;
    let stale=false, busy=false;
    const panel=el("dialog","appearanceDialog");
    panel.setAttribute("aria-labelledby","appearanceTitle");
    panel.append(el("h3","appearanceTitle","外观与排版"));
    const form=el("form");
    const fields=el("div","appearanceOptions");
    function field(label,control){
        const row=el("label");
        row.append(el("span",null,label),control);
        fields.append(row);
        return row;
    }
    const mode=el("select","appearanceMode");
    options(mode,modes);
    field("显示模式",mode);
    const palette=el("select","appearancePalette");
    const paletteLabel=field("配色",palette).firstElementChild;
    const code=el("select","appearanceCode");
    options(code,codeChoices);
    const codeLabel=field("代码配色",code).firstElementChild;
    const summary=el("p","appearanceSummary");
    const forgetButton=button("appearanceForget","移除此主题");
    fields.append(summary,forgetButton);
    const controls={};
    for(const [name,title,min,max,step] of sliders){
        const range=el("input","appearance"+name[0].toUpperCase()+name.slice(1));
        Object.assign(range,{type:"range",min,max,step});
        const output=el("output","appearance-"+name);
        field(title,range).append(output);
        controls[name]={range,output};
        let start;
        range.oninput=range.onchange=e=>{
            if(Number(range.value)!==draft[name]){
                start??=normalize(draft);
                previous=start;
                draft[name]=Number(range.value);
                update();
            }
            if(e.type==="change")start=null;
        };
    }
    const wrap=el("input","appearanceCodeWrap");
    wrap.type="checkbox";
    field("代码自动换行",wrap);
    const sample=el("p","appearanceSample");
    sample.append("春水初生，",el("mark",null,"春林初盛"),"。 ",el("code",null,"theme.css"));
    const block=el("pre","appearanceCodeSample");
    const snippet=el("code",null,"const notes = 12; // 读书笔记\nreturn \"清晨\";");
    block.append(snippet);
    highlightCode(snippet,"js");
    fields.append(sample,block);
    const source=el("input","appearanceThemePath");
    Object.assign(source,{type:"text",placeholder:"主题目录或 ZIP 的本地绝对路径",autocomplete:"off",spellcheck:false});
    source.setAttribute("aria-label",source.placeholder);
    const load=button("appearanceThemeLoad","预览主题");
    const row=el("div","appearanceLoad");
    row.append(source,load);
    const file=el("input","appearanceThemeFile");
    Object.assign(file,{type:"file",accept:".css"});
    const upload=el("label","appearanceUpload");
    upload.append(el("span",null,"单个 CSS 文件"),file);
    const help=el("p","appearanceHelp",
        "按明暗模式分别保存配色。导入只提取支持的思源颜色，不加载脚本、字体和外链。保存同名主题会替换原配色。部分颜色将按对比度调整。");
    fields.append(row,upload,help);
    const status=el("p","appearanceStatus");
    status.setAttribute("role","status");
    const reset=button("appearanceReset","恢复默认");
    const undo=button("appearanceUndo","撤销更改");
    const reload=button("appearanceReload","重载最新设置");
    const cancel=button("appearanceCancel","取消");
    const save=el("button","appearanceSave","保存");
    save.type="submit";
    const actions=el("div");
    actions.className="row";
    actions.append(reset,undo,reload,cancel,save);
    form.append(fields,status,actions);
    panel.append(form);
    document.body.append(panel);

    function update(){
        const active=scheme(draft);
        render(root,draft,active);
        mode.value=draft.mode;
        paletteLabel.textContent=modes[active]+"配色";
        codeLabel.textContent=modes[active]+"代码配色";
        options(palette,paletteChoices(draft,active));
        palette.value=draft.palettes[active];
        code.value=draft.code[active];
        wrap.checked=draft.wrap;
        const current=selected(draft,active);
        forgetButton.hidden=!current;
        summary.textContent=["light","dark"].map(s=>modes[s]+" · "+paletteChoices(draft,s)[draft.palettes[s]]
            +" / "+codeChoices[draft.code[s]]).join("\n");
        for(const [name,,,,,unit] of sliders){
            controls[name].range.value=String(draft[name]);
            controls[name].output.value=draft[name]+unit;
        }
        fields.inert=busy;
        save.disabled=busy||stale;
        undo.disabled=busy||!previous;
        reset.disabled=busy;
        reload.hidden=!stale;
        reload.disabled=busy;
        panel.setAttribute("aria-busy",String(busy));
        if(stale)status.textContent="其他窗口已保存新设置。重载会放弃当前预览，取消也可查看最新外观。";
    }
    function sync(){
        stale=read().raw!==original.raw;
        update();
    }
    dialog={sync,update};
    function change(edit,message=""){
        const prior=normalize(draft);
        edit();
        if(JSON.stringify(draft)!==JSON.stringify(prior))previous=prior;
        status.textContent=message;
        update();
    }
    mode.onchange=mode.oninput=()=>change(()=>{draft.mode=mode.value;});
    palette.onchange=palette.oninput=()=>change(()=>{draft.palettes[scheme(draft)]=palette.value;});
    code.onchange=code.oninput=()=>change(()=>{draft.code[scheme(draft)]=code.value;});
    wrap.onchange=()=>change(()=>{draft.wrap=wrap.checked;});
    forgetButton.onclick=()=>change(()=>forget(draft,scheme(draft)),"保存后从本机设置移除该主题，原文件保留。");
    reset.onclick=()=>change(()=>{draft=normalize();},"保存后恢复默认外观并清除已导入的配色。");
    undo.onclick=()=>{
        if(!previous||busy)return;
        [previous,draft]=[normalize(draft),previous];
        status.textContent="已切换到上一次设置，保存后生效。再次点击可切回。";
        update();
    };
    reload.onclick=()=>{
        original=read();
        stale=false;
        draft=normalize(original.state);
        previous=original.last;
        status.textContent="已重载本机设置。";
        update();
    };
    async function inspect(readTheme,custom){
        if(busy)return;
        busy=true;
        status.textContent="正在提取配色…";
        update();
        try{
            const theme=await readTheme();
            if(!panel.open)return;
            const active=scheme(draft);
            change(()=>importTheme(draft,theme,active,custom),
                (theme[active]?"":"已切换到此主题支持的明暗模式。")+"正在预览，保存后在本机生效。");
        }catch(error){
            status.textContent=String(error);
        }finally{
            busy=false;
            if(panel.open)update();
        }
    }
    load.onclick=()=>inspect(()=>api("inspect_theme",{path:source.value}),false);
    source.onkeydown=event=>{
        if(event.key==="Enter"&&!event.isComposing){event.preventDefault();load.click();}
    };
    file.onchange=()=>{
        const picked=file.files[0];
        file.value="";
        if(!picked)return;
        if(picked.size>1024*1024){
            status.textContent="请选择不超过 1 MiB 的 theme.css。";
            return;
        }
        return inspect(async()=>api("theme_colors",{css:await picked.text()}),true);
    };
    cancel.onclick=()=>panel.close();
    form.onsubmit=event=>{
        event.preventDefault();
        if(busy||stale||!panel.open)return;
        try{
            if(localStorage.getItem(key)!==original.raw){
                stale=true;
                update();
                return;
            }
            const state=normalize(draft);
            const previous=JSON.stringify(state)===JSON.stringify(original.state)?original.last:original.state;
            localStorage.setItem(key,JSON.stringify({...state,previous}));
        }catch{
            status.textContent="本地存储不可用，外观尚未保存。";
            return;
        }
        channel.postMessage("updated");
        panel.close();
    };
    panel.onclose=()=>{
        dialog=null;
        panel.remove();
        refresh();
    };
    update();
    if(original.error)status.textContent="无法读取上次设置，已采用默认外观。";
    panel.showModal();
}
