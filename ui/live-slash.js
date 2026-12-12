import {generatedSource} from "./live-source-model.js";
// Structural actions never consume the anchor's rich inline runs.
import {point} from "./live-model.js";
import {beforeRow,context,outline} from "./live-outline.js";

const wrappers=new Set(["bullet","number","task","quote"]);
const commands=[
    ...[..."一二三四五六"].map((n,i)=>[
        "h"+(i+1), n+"级标题", "heading"+(i+1)+" "+["yijibiaoti yjbt","erjibiaoti ejbt","sanjibiaoti sjbt",
            "sijibiaoti sjbt","wujibiaoti wjbt","liujibiaoti ljbt"][i]+" "+"#".repeat(i+1)
    ]),
    ["paragraph","段落","正文 普通段落 p duanluo dl"],
    ["bullet","无序列表","unordered list ul wuxuliebiao wxlb"],
    ["number","有序列表","ordered list ol youxuliebiao yxlb"],
    ["task","任务列表","待办 复选框 todo check renwuliebiao rwlb"],
    ["quote","引述","引用块 blockquote bq yinshu ys"],
    ["code","代码块","code block daimakuai dmk"],
    ["math","数学公式块","公式 math block formulas latex shuxuegongshikuai sxgsk"],
    ["divider","分隔线","分割线 line hr thematic break fengexian fgx ---"]
].map(([id,label,aliases])=>({id,label,aliases,
    hint:["code","math","divider"].includes(id)?"插在当前段落前":"转换当前段落"}));

export function slashTrigger(row,sel,input) {
    if (!["/","／","、"].includes(input) || sel.start!==sel.end || row.hiddenHeading ||
        !row.id && !row.created || input==="、" && sel.start!==0) return false;
    const p=point(row.runs,sel.start,sel.bias);
    if (!p || p.styles.length || p.ial || p.node?.Properties) return false;
    if (!sel.start) return true;
    const previous=row.runs.find(r=>r.start<sel.start && r.end>=sel.start);
    return !!previous && !previous.atomic && /\s/.test(previous.value[sel.start-previous.start-1]);
}
function enabled(row,id) {
    if (row.hiddenHeading || !row.id && !row.created) return false;
    if (wrappers.has(id)) return !row.level && context(row)!=="item";
    if (id==="paragraph" || /^h[1-6]$/.test(id)) {
        return !row.legacyHeading && (row.level||0)!==(Number(id[1])||0);
    }
    return ["code","math","divider"].includes(id);
}
export function matches(row,query) {
    const key=query.trim().toLowerCase();
    const words=key.split(/\s+/);
    function score({id,label,aliases}) {
        if (!key) return 1;
        if (key===id || key===label || aliases.split(" ").includes(key)) return 0;
        if (id.startsWith(key) || label.startsWith(key) || aliases.startsWith(key)) return 1;
        return 2;
    }
    return commands.filter(c=>enabled(row,c.id) &&
        words.every(w=>(c.id+" "+c.label+" "+c.aliases).includes(w))).sort((a,b)=>score(a)-score(b));
}
function heading(row,sel,level) {
    let nodes=row.nodes;
    const marker=nodes[0];
    if (marker?.Type==="NodeHeadingC8hMarker") {
        if (marker.Data!=="#".repeat(row.level)+" " || Object.keys(marker).some(k=>k!=="Type" && k!=="Data") ||
            nodes[1]?.Type==="NodeKramdownSpanIAL") throw Error("请保留带扩展属性的旧标题标记。");
        nodes=nodes.slice(1);
        if (level) nodes.unshift({...marker,Data:"#".repeat(level)+" "});
    }
    return {after:[{row,nodes,level}],offset:sel.start,bias:level?sel.bias:undefined,
        edits:[{kind:"slash",path:row.path,command:{action:"heading",level}}]};
}

function payload(action,fields) {
    if (action==="divider") return [{action},{Type:"NodeThematicBreak"}];
    const source=(fields.source??"").replace(/\r\n?/g,"\n");
    const max=action==="math"?32:256;
    if (!source.trim() || /[\x00-\x08\x0b-\x1f\x7f-\x9f]/.test(source) || new TextEncoder().encode(source).length>max*1024)
        throw Error("请填写有效内容，最多 "+max+" KiB。");
    if (action==="math") return [{action,source},{Type:"NodeMathBlock",Data:source}];
    const language=(fields.language??"").trim();
    if (!/^[a-zA-Z0-9+#_.-]{0,40}$/.test(language) ||
        /^(mermaid|echarts|graphviz|flowchart|mindmap|plantuml|abc|infographic)$/i.test(language))
        throw Error("请使用普通代码语言名称，不支持可执行图表。");
    if (source.includes("`".repeat(4096))) throw Error("代码围栏过长。");
    return [{action,source,language},{Type:"NodeCodeBlock",CodeBlockInfo:btoa(language),Data:source}];
}

export function slash(row,sel,id,fields={},makeScope) {
    if (sel.start!==sel.end || !enabled(row,id)) throw Error("请在可编辑的段落中放置光标。");
    if (wrappers.has(id)) return outline(row,sel,id,makeScope);
    if (id==="paragraph" || /^h[1-6]$/.test(id)) return heading(row,sel,Number(id[1])||0);
    const [command,raw]=payload(id,fields);
    const source=id==="divider"?null:generatedSource(raw,makeScope?.(raw));
    const after=source?[{row:source,nodes:source.nodes},{row,nodes:row.nodes}]:undefined;
    return {...beforeRow(row,raw,makeScope,source),after,nodes:row.nodes,offset:sel.start,bias:sel.bias,
        edits:[{kind:"slash",path:row.path,command}]};
}
