const types = {
    NodeDocument:"文档标题", NodeHeading:"标题块", NodeParagraph:"段落",
    NodeCodeBlock:"代码", NodeMathBlock:"公式", NodeTable:"表格", NodeHTMLBlock:"HTML",
    NodeImage:"图片识别文字（OCR）"
};

function create(tag, id, text) {
    const el = document.createElement(tag);
    if (id) el.id = id;
    if (text) el.textContent = text;
    return el;
}

export async function openSearch(api,book,query,onSelect) {
    const books = await api("books");
    const panel = create("dialog","searchDialog");
    panel.setAttribute("aria-labelledby","blockSearchTitle");
    const header = create("div");
    header.className = "row";
    const close = create("button","searchClose","关闭");
    close.onclick = () => panel.close();
    panel.onclose = () => panel.remove();
    header.append(create("h3","blockSearchTitle","搜索文档与块"), close);

    const form = create("form");
    const text = create("input","searchText");
    text.type = "search";
    text.value = query || "";
    text.placeholder = "搜索标题、块内文字或图片识别文字";
    const submit = create("button","searchSubmit","搜索");
    const notebook = create("select","searchBook");
    notebook.append(new Option("全部笔记本",""),...books.map(b => new Option(b.name,b.id)));
    notebook.value = book || "";
    const kind = create("select","searchKind");
    kind.append(new Option("全部类型",""),...Object.entries(types).map(([key,name]) => new Option(name,key)));
    const tag = create("input","searchTag");
    tag.placeholder = "标签（含子标签）";
    for (const [el,name] of [[text,text.placeholder],[notebook,"笔记本"],[kind,"块类型"],[tag,tag.placeholder]]) {
        el.setAttribute("aria-label",name);
    }
    form.append(text,submit,notebook,kind,tag);
    const status = create("p","searchStatus","填写搜索词、标签或选择块类型，按回车搜索。");
    status.setAttribute("role","status");
    const results = create("div","searchResults");
    const more = create("button","searchMore","继续搜索");
    more.hidden = true;
    panel.append(header,form,status,results,more);
    document.body.append(panel);
    panel.showModal();
    text.focus();
    text.select();

    function item(row) {
        const btn = create("button");
        btn.className = "search-hit";
        btn.dataset.block = row.block;
        btn.dataset.id = row.id;
        const summary = [row.book, row.title || "无标题", types[row.kind]].join("　/　");
        btn.append(create("b",null,summary));
        if (row.previous) btn.append(create("small",null,row.previous));
        const preview = create("span");
        preview.append(row.before);
        if (row.matched) preview.append(create("mark",null,row.matched));
        preview.append(row.after);
        btn.append(preview);
        if (row.following) btn.append(create("small",null,row.following));
        btn.onclick = () => {
            panel.close();
            onSelect(row.id,row.block);
        };
        return btn;
    }

    let params;
    async function run() {
        submit.disabled = more.disabled = true;
        status.textContent = "正在搜索…";
        try {
            const page = await api("search",params);
            if (!panel.open) return;
            results.append(...page.hits.map(item));
            params.cursor = page.next;
            more.hidden = !page.next;
            const count = results.childElementCount;
            status.textContent = count ? "已找到 " + count + " 条" : page.next ? "本批未匹配到内容" : "未找到匹配内容";
            if (page.next) status.textContent += "，可继续搜索后续内容";
        } catch (e) {
            status.textContent = String(e);
        } finally {
            submit.disabled = more.disabled = false;
        }
    }
    more.onclick = run;
    form.onsubmit = event => {
        event.preventDefault();
        if (submit.disabled) return;
        params = {book:Number(notebook.value) || null, query:text.value, kind:kind.value, tag:tag.value, cursor:null};
        results.replaceChildren();
        more.hidden = true;
        run();
    };
    if (text.value.trim()) submit.click();
}
