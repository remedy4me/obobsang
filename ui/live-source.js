// Source editing owns a native textarea. The optional preview is rebuilt
// independently using the reader's text-only code / safe MathML renderers.
import {indent,newline,sourceError} from "./live-source-model.js";

function add(parent,tag,id,text) {
    const el=document.createElement(tag);
    if (id) el.id=id;
    if (text) el.textContent=text;
    parent.append(el);
    return el;
}
function point(input,language) {
    return {start:input.selectionStart,bias:{end:input.selectionEnd,direction:input.selectionDirection,
        language:input===language}};
}
function raw(row,text,language) {
    return row.source==="math"?{Type:"NodeMathBlock",Data:text}:
        {Type:"NodeCodeBlock",CodeBlockInfo:btoa(language),Data:text};
}

export function sourceEditor({render,bind,open,change,history,exit,move,reschedule,notify}) {
    let entry,width="4",show=true;
    function replace(row,el) {
        row.host.replaceWith(el);
        row.host=el;
        el.dataset.liveLine="";
        if (row.id) el.dataset.block=row.id;
        bind(row);
    }
    function decorate(row) {
        if (row.host.classList.contains("liveSourceBlock")) return;
        if (row.source==="math") {
            // Formula metadata and the existing reader's source dialog stay
            // on the inner element. Rendering MathML replaces its children.
            const old=row.host;
            replace(row,document.createElement("div"));
            if (old.dataset.block===row.id) delete old.dataset.block;
            row.host.append(old);
        }
        const box=row.host;
        box.classList.add("liveSourceBlock");
        if (row.contentID) {
            const child=box.querySelector(row.source==="code"?"code":".formula-display");
            if (child && !box.querySelector("[data-block]")) child.dataset.block=row.contentID;
        }
        const button=add(box,"button");
        button.className="liveSourceEdit";
        button.type="button";
        button.dataset.label=row.source==="math"?"编辑公式":"编辑代码";
        button.title=button.dataset.label+" · F2";
        button.setAttribute("aria-label",button.dataset.label);
        button.onclick=e=>{e.preventDefault();e.stopPropagation();open(row);};
        box.tabIndex=0;
        box.onkeydown=e=>{
            if (e.isComposing || e.keyCode===229 || e.key!=="F2" && (e.target!==box || e.key!=="Enter")) return;
            e.preventDefault();e.stopPropagation();open(row);
        };
    }
    function mount(row) {
        const math=row.source==="math",panel=document.createElement("div");
        panel.id="liveSourcePanel";
        replace(row,panel);
        const bar=add(panel,"div","liveSourceBar");
        add(bar,"b",null,math?"公式源码":"代码");
        const language=add(bar,"input","liveSourceLanguage");
        language.hidden=math;
        language.autocomplete="off";
        language.spellcheck=false;
        language.placeholder="语言（可选）";
        language.setAttribute("aria-label","代码语言");
        const tab=add(bar,"select","liveSourceTab");
        tab.setAttribute("aria-label","缩进方式");
        tab.append(new Option("2 空格","2"),new Option("4 空格","4"),new Option("制表符","tab"));
        tab.value=width;
        const toggle=add(bar,"button","liveSourceToggle","预览");
        const stats=add(bar,"small","liveSourcePosition");
        const text=add(panel,"textarea","liveSourceText");
        text.setAttribute("aria-label",math?"LaTeX 公式源码":"代码正文");
        text.spellcheck=false;
        text.autocapitalize="off";
        text.autocomplete="off";
        text.wrap="off";
        text.rows=Math.min(18,Math.max(5,row.nodes[0].Data.split("\n",19).length+1));
        const error=add(panel,"div","liveSourceError");
        error.setAttribute("role","alert");
        const preview=add(panel,"div","liveSourcePreview");
        add(panel,"small",null,"Tab 缩进 · Shift+Tab 提级 · Alt+↑ ↓ 切换块 · Esc 保存退出");
        let timer,previous,ime=false;
        const unit=()=>width==="tab"?"\t":" ".repeat(Number(width));
        function statsAt() {
            const before=text.value.slice(0,text.selectionDirection==="backward"?text.selectionStart:text.selectionEnd);
            stats.textContent=(before.split("\n").length)+" 行 "+(before.length-before.lastIndexOf("\n"))+" 列";
        }
        function update() {
            clearTimeout(timer);
            toggle.setAttribute("aria-pressed",String(show));
            const reason=sourceError(row.source,text.value,language.value);
            error.textContent=reason;
            preview.hidden=!show || !!reason;
            if (preview.hidden) return preview.replaceChildren();
            timer=setTimeout(()=>{
                if (entry?.panel!==panel || ime) return;
                preview.replaceChildren(render(raw(row,text.value,language.value)));
            },160);
        }
        tab.onchange=()=>{width=tab.value;};
        toggle.onclick=()=>{show=!show;update();text.focus();};
        function commit(input) {
            if (entry?.panel!==panel || ime) return;
            const next=point(input,language);
            change(row,previous??next,text.value,language.value,next);
            previous=next;
            update();
            statsAt();
        }
        function transform(fn) {
            const start=text.selectionStart,end=text.selectionEnd,direction=text.selectionDirection;
            previous=point(text,language);
            const edit=fn(text.value,start,end);
            const top=text.scrollTop,left=text.scrollLeft;
            text.value=edit.text;
            text.setSelectionRange(edit.start,edit.end,direction);
            text.scrollTop=top;text.scrollLeft=left;
            commit(text);
        }
        for (const input of [text,language]) {
            input.addEventListener("compositionstart",()=>{previous=point(input,language);ime=true;});
            input.addEventListener("compositionend",()=>{
                ime=false;
                if (entry?.panel===panel) {commit(input);reschedule();}
            });
            input.onbeforeinput=e=>{
                if (ime || e.isComposing) return;
                if (["historyUndo","historyRedo"].includes(e.inputType)) {
                    e.preventDefault();history(e.inputType==="historyUndo");
                } else previous=point(input,language);
            };
            input.oninput=e=>{if(!e.isComposing)commit(input);};
            input.onkeydown=e=>{
                if (ime || e.isComposing || e.keyCode===229) return;
                const key=e.key.toLowerCase(),combo=e.ctrlKey||e.metaKey;
                let run;
                if (combo && (key==="z" || key==="y")) run=()=>history(key==="z" && !e.shiftKey);
                else if (key==="escape" || combo && key==="enter") run=exit;
                else if (input===language && key==="enter") run=()=>text.focus();
                else if (input===text && key==="tab" && !combo && !e.altKey)
                    run=()=>transform((v,a,b)=>indent(v,a,b,e.shiftKey,unit()));
                else if (input===text && key==="enter" && !e.shiftKey && !e.altKey)
                    run=()=>transform((v,a,b)=>newline(v,a,b,math?null:unit()));
                else if (input===text && !combo && !e.shiftKey && (key==="arrowup" || key==="arrowdown")) {
                    const down=key==="arrowdown";
                    if (e.altKey || text.selectionStart===text.selectionEnd &&
                        text.selectionStart===(down?text.value.length:0)) run=()=>move(down);
                }
                if (run) {e.preventDefault();e.stopPropagation();run();}
            };
        }
        text.onselect=text.onkeyup=text.onclick=statsAt;
        entry={row,panel,text,language,get composing(){return ime;},stop(){clearTimeout(timer);},
            sync(offset,bias) {
                const n=row.nodes[0];
                if (text.value!==n.Data) text.value=n.Data;
                if (language.value!==n.language) language.value=n.language;
                const input=bias?.language?language:text;
                const focus=document.activeElement!==input;
                if (focus) input.focus({preventScroll:true});
                if (focus || input.selectionStart!==offset || input.selectionEnd!==(bias?.end??offset))
                    input.setSelectionRange(offset,bias?.end??offset,bias?.direction||"none");
                previous=point(input,language);
                if (focus) input.scrollIntoView({block:"nearest"});
                statsAt();update();
            }};
    }
    return {
        decorate,
        get composing(){return !!entry?.composing;},
        activate(row,offset,bias) {
            if (!entry) mount(row);
            entry.sync(offset,bias);
        },
        valid() {
            if (!entry) return true;
            if (entry.composing) return false;
            const message=sourceError(entry.row.source,entry.text.value,entry.language.value);
            if (message) {notify(message);return false;}
            return true;
        },
        leave() {
            if (!entry) return;
            const {row}=entry,n=row.nodes[0];
            entry.stop();entry=null;
            replace(row,render(raw(row,n.Data,sourceError(row.source,n.Data,n.language)?"":n.language)));
            decorate(row);
        },
        copy(reader) {
            if (!entry) return reader.innerText;
            const {panel,text}=entry;
            const pre=document.createElement("pre");
            pre.textContent=text.value;
            panel.before(pre);panel.hidden=true;
            try {return reader.innerText;}
            finally {panel.hidden=false;pre.remove();}
        }
    };
}
