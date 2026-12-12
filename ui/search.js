const types = {
    NodeDocument:"文档标题", NodeHeading:"标题块", NodeParagraph:"段落",
    NodeCodeBlock:"代码", NodeMathBlock:"公式", NodeTable:"表格", NodeHTMLBlock:"HTML"
};
const extraTypes = {
    NodeList:"列表", NodeListItem:"列表项", NodeBlockquote:"引述", NodeSuperBlock:"超级块",
    NodeMindmap:"思维导图", NodeMindmapItem:"导图项", NodeCustomBlock:"自定义块", NodeCallout:"提示块"
};
const kinds = {...types,...extraTypes,NodeImage:"图片识别文字（OCR）"};
const entity = {"&lt;":"<","&gt;":">","&amp;":"&","&#34;":'"',"&#39;":"'","&#13;":"\r"};
const decode = s => s.replace(/&(?:lt|gt|amp|#34|#39|#13);/g, x => entity[x]);

// Only the two search delimiters are interpreted. Literal markup, links and
// asset locations are always text, including after decoding entities.
function marked(el, value) {
    let highlighted = false;
    for (const part of value.split(/(<mark>|<\/mark>)/)) {
        if (part === "<mark>") highlighted = true;
        else if (part === "</mark>") highlighted = false;
        else if (part) el.append(highlighted ? create("mark",null,decode(part)) : decode(part));
    }
}

function create(tag, id, text) {
    const el = document.createElement(tag);
    if (id) el.id = id;
    if (text) el.textContent = text;
    return el;
}

function select(id, label, options) {
    const control = create("select",id);
    control.setAttribute("aria-label",label);
    for (const [key,name] of options) control.append(new Option(name,key));
    return control;
}

function toggle(id, name, checked) {
    const label = create("label");
    const input = create("input",id);
    input.type = "checkbox";
    input.checked = checked;
    label.append(input,name);
    return [label,input];
}

export async function openSearch(api,book,query,onSelect) {
    const books = await api("books");
    const panel = create("dialog","searchDialog");
    panel.setAttribute("aria-labelledby","blockSearchTitle");
    const header = create("div");
    header.className = "row";
    const mode = select("searchMode","搜索方式",[
        ["classic","原文与 OCR"],["0","全文关键词"],["1","查询语法"],["3","正则表达式"]
    ]);
    const close = create("button","searchClose","关闭");
    close.onclick = () => panel.close();
    header.append(create("h3","blockSearchTitle","搜索文档与块"),mode,close);

    const form = create("form");
    const text = create("input","searchText");
    text.type = "search";
    text.value = query || "";
    text.setAttribute("aria-label","搜索内容");
    text.setAttribute("aria-describedby","searchHint");
    const submit = create("button","searchSubmit","搜索");
    const notebook = select("searchBook","笔记本",[["","全部笔记本"],...books.map(b => [b.id,b.name])]);
    notebook.value = book || "";
    const kind = select("searchKind","块类型",[]);
    const tag = create("input","searchTag");
    tag.placeholder = "标签（含子标签）";
    tag.setAttribute("aria-label",tag.placeholder);
    const order = select("searchOrder","排序",[
        [0,"默认排序"],[7,"相关度从高到低"],[6,"相关度从低到高"],[4,"最近更新"],[3,"最早更新"],
        [2,"最近创建"],[1,"最早创建"],[5,"文档内顺序"]
    ]);
    const size = select("searchSize","每页条数",[[20,"每页 20 条"],[50,"每页 50 条"],[100,"每页 100 条"]]);
    const subtype = select("searchSubtype","子类型",[]);
    const [groupLabel,group] = toggle("searchGroup","按文档分组",false);
    const [pathLabel,path] = toggle("searchPath","匹配路径",true);
    const options = create("div","searchOptions");
    options.append(order,size,subtype,groupLabel,pathLabel);
    const hint = create("small","searchHint");
    form.append(text,submit,notebook,kind,tag,options,hint);
    const status = create("p","searchStatus","填写搜索词、标签或选择块类型，按回车搜索。");
    status.setAttribute("role","status");
    const results = create("div","searchResults");
    const more = create("button","searchMore","继续搜索");
    const prev = create("button","searchPrevious","上一页");
    const next = create("button","searchNext","下一页");
    const position = create("span","searchPosition");
    const pages = create("div","searchPages");
    const cancel = create("button","searchCancel","停止搜索");
    pages.append(prev,position,next);
    pages.hidden = cancel.hidden = more.hidden = true;
    panel.append(header,form,status,cancel,results,more,pages);

    let params, page=1, serial=0, active=false;
    const advanced = () => mode.value !== "classic";
    const release = () => {
        serial++;
        if (active) api("cancel_search").catch(() => {});
        active=false;
    };
    panel.onclose = () => {release(); panel.remove();};
    function subtypes() {
        let values = [];
        if (kind.value === "NodeHeading") values = Array.from({length:6},(_,i) => ["h"+(i+1),"H"+(i+1)]);
        if (["NodeList","NodeListItem"].includes(kind.value)) values = [["u","无序"],["o","有序"],["t","任务"]];
        subtype.replaceChildren(new Option("全部子类型",""),...values.map(([v,n]) => new Option(n,v)));
        subtype.hidden = !values.length;
    }
    function configure() {
        const full = advanced();
        const oldKind = kind.value;
        kind.replaceChildren(new Option(full ? "常用块类型" : "全部类型",""));
        for (const [key,name] of Object.entries(kinds)) {
            if (full ? key !== "NodeImage" : !extraTypes[key]) kind.append(new Option(name,key));
        }
        if ([...kind.options].some(o=>o.value===oldKind)) kind.value = oldKind;
        subtypes();
        options.hidden = !full;
        pathLabel.hidden = mode.value !== "0";
        order.querySelectorAll("option").forEach(o => {
            o.disabled = mode.value === "3" && ["6","7"].includes(o.value);
            if (o.selected && o.disabled) order.value="0";
        });
        const examples = {
            classic:"搜索标题、块内文字或图片识别文字",
            0:"例如  项目 预算",
            1:'例如  (预算 OR 成本) NOT 草稿',
            3:"例如  会议记录\\s*[0-9]+"
        };
        text.placeholder=examples[mode.value];
        hint.textContent={
            classic:"逐字匹配，支持图片识别文字和按类型浏览。",
            0:"用空格分隔多个词，可跨块匹配同一文档。也可直接查找块 ID。",
            1:'支持 AND、OR、NOT、NEAR、双引号短语，以及 content:、name:、alias:、tag:。',
            3:"区分大小写，(?i) 可忽略大小写。不支持反向引用和环视。"
        }[mode.value];
        results.replaceChildren();
        more.hidden=pages.hidden=true;
        if (!full) release();
    }
    mode.onchange = () => {configure();status.textContent="输入搜索词，按回车搜索。";text.focus();};
    kind.onchange = subtypes;
    order.onchange = () => {if (order.value==="5") group.checked=true;};
    group.onchange = () => {if (!group.checked && order.value==="5") order.value="0";};
    configure();
    document.body.append(panel);
    panel.showModal();
    text.focus();
    text.select();

    function item(id, block, title) {
        const btn = create("button");
        btn.className = "search-hit";
        btn.dataset.block = block;
        btn.dataset.id = id;
        btn.append(create("b",null,title));
        btn.onclick = () => {panel.close();onSelect(id,block);};
        return btn;
    }
    function classic(row) {
        const btn = item(row.id,row.block,[row.book,row.title||"无标题",kinds[row.kind]].join("　/　"));
        if (row.previous) btn.append(create("small",null,row.previous));
        const preview = create("span");
        preview.append(row.before);
        if (row.matched) preview.append(create("mark",null,row.matched));
        preview.append(row.after);
        btn.append(preview);
        if (row.following) btn.append(create("small",null,row.following));
        return btn;
    }
    function block(row) {
        const btn=item(row.note,row.local ? "" : row.id,"");
        btn.firstChild.append(row.bookName);
        marked(btn.firstChild,row.hPath);
        btn.firstChild.append("　·　"+(kinds[row.type]||row.type));
        for (const field of ["name","alias","tag"]) {
            if (row[field].includes("<mark>")) {
                const attr=create("small");
                marked(attr,row[field]);btn.append(attr);
            }
        }
        const snippet=create("span");
        marked(snippet,row.content||"（空块）");
        btn.append(snippet);
        return btn;
    }
    function busy(value) {
        for (const el of [mode,...form.elements,prev,next,more]) el.disabled=value;
        cancel.hidden=!value||!advanced();
    }
    cancel.onclick=()=>{release();busy(false);status.textContent="搜索已取消";};
    async function run(target=1) {
        const current=++serial;
        busy(true);
        status.textContent=advanced()&&!active ? "正在建立临时索引并搜索…" : "正在搜索…";
        try {
            if (!advanced()) {
                const found=await api("search",params);
                if (!panel.open || current!==serial) return;
                results.append(...found.hits.map(classic));
                params.cursor=found.next;
                more.hidden=!found.next;
                const count=results.childElementCount;
                status.textContent=count ? "已找到 "+count+" 条" : found.next ? "本批未匹配到内容" : "未找到匹配内容";
                if (found.next) status.textContent+="，可继续搜索后续内容";
                return;
            }
            active=true;
            const found=await api("full_search",{request:{...params,page:target}});
            if (!panel.open || current!==serial) return;
            page=target;
            results.replaceChildren();
            for (const row of found.blocks) {
                if (!row.children) results.append(block(row));
                else {
                    const section=create("section");
                    const heading=create("h4");
                    marked(heading,row.content);
                    section.append(heading,...row.children.map(block));
                    results.append(section);
                }
            }
            results.scrollTop=0;
            const count=found.matchedRootCount;
            status.textContent=!count ? "未找到匹配内容" : found.docMode ?
                "跨块匹配 "+count+" 篇文档" : found.matchedBlockCount+" 个块，来自 "+count+" 篇文档";
            position.textContent=page+" / "+found.pageCount;
            pages.hidden=found.pageCount<=1;
            prev.hidden=page===1;
            next.hidden=page>=found.pageCount;
        } catch (e) {
            if (current===serial) status.textContent=String(e);
        } finally {
            if (current===serial) busy(false);
        }
    }
    more.onclick=()=>run();
    prev.onclick=()=>run(page-1);
    next.onclick=()=>run(page+1);
    form.onsubmit=event=>{
        event.preventDefault();
        if (submit.disabled) return;
        if (advanced()&&!text.value.trim()) {
            status.textContent="请输入全文搜索词。";text.focus();return;
        }
        params={book:Number(notebook.value)||null,query:text.value,tag:tag.value};
        if (advanced()) {
            Object.assign(params,{method:Number(mode.value),orderBy:Number(order.value),
                groupBy:Number(group.checked),pageSize:Number(size.value),searchHPath:path.checked});
            if (kind.value) {
                const name=kind.value==="NodeHTMLBlock" ? "htmlBlock" : kind.value[4].toLowerCase()+kind.value.slice(5);
                params.types={[name]:true};
                if (subtype.value) params.subTypes={[name]:{[subtype.value]:true}};
            }
        } else Object.assign(params,{kind:kind.value,cursor:null});
        results.replaceChildren();
        more.hidden=pages.hidden=true;
        run();
    };
    if (text.value.trim()) submit.click();
}
