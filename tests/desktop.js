(async function () {
    const el = id => document.getElementById(id);
    const input = (id, value) => {
        el(id).value = value;
        el(id).dispatchEvent(new Event("input"));
    };
    async function wait(label, condition) {
        for (let n = 0; n < 100; n++) {
            if (condition()) return;
            await new Promise(resolve => setTimeout(resolve, 50));
        }
        throw Error(label + " / " + el("status").innerText + " / " + el("message").innerText + " / " + [el("pluginError"),el("blockError"),el("titleError"),el("ocrError"),el("ocrStatus"),el("tableError")].map(e=>e?.innerText || "").join(" "));
    }
    const finish = error => window.__TAURI__.core.invoke("finish", {error});
    try {
        await wait("bootstrap", () => el("book").options.length > 1 && el("status").innerText !== "正在读取…");
        const win = window.__TAURI__.window.getCurrentWindow();
        const channel = new BroadcastChannel("desktop-test");
        if (win.label !== "main") {
            if (el("title").value === "冲突测试") {
                const start = new Promise(resolve => channel.onmessage = resolve);
                channel.postMessage("ready");
                await start;
                input("body", "最新版本");
                document.dispatchEvent(new KeyboardEvent("keydown", {key: "s", ctrlKey: true}));
                await wait("conflicting save", () => el("items").innerText.includes("最新版本"));
                await win.destroy();
                return;
            }
            await wait("second window", () => el("body").value === "Rust 保存到磁盘");
            input("body", "第二窗口已修改");
            await wait("secondary save", () => el("items").innerText.includes("第二窗口已修改"));
            await win.destroy();
            return;
        }
        async function pluginSmoke(restart) {
            el("plugins").click();
            const ready = () => el("pluginsDialog")?.getAttribute("aria-busy") === "false";
            const find = cls => document.querySelector(".plugin-" + cls);
            const usage = count => find("usage")?.textContent.includes("· " + count + " 项");
            await wait("plugins",ready);
            if (!restart) {
                input("pluginPath",window.testPlugin);
                el("pluginInstall").click();
                await wait("disabled plugin", () => ready() && find("load")?.disabled);
                find("toggle").click();
                await wait("enable plugin", () => ready() && !find("load").disabled);
            }
            if (!usage(restart ? 1 : 0)) throw Error("unexpected plugin storage at startup");
            find("load").click();
            await wait("list commands", () => ready() && find("command")?.textContent === "显示问候");
            async function greet(number) {
                find('command[data-key="hello"]').click();
                await wait("plugin greeting " + number, () => ready() && usage(1) &&
                    find("messages").innerText.includes("你好，来自 obobsang-hello · 第 " + number + " 次问候"));
            }
            await greet(restart ? 2 : 1);
            if (restart) {
                find('command[data-key="reset"]').click();
                await wait("remove plugin data", () => ready() && usage(0) &&
                    find("messages").innerText.includes("问候计数已重置"));
                await greet(1);
                find("clear").click();
                find("cancel").click();
                if (!usage(1) || !find("confirmation").hidden) throw Error("plugin clear cancellation");
                await greet(2);
                find("clear").click();
                find("confirm").click();
                await wait("confirm plugin data reset", () => ready() && usage(0) && find("clear").hidden);
                find("load").click();
                await wait("reload after plugin reset", () => ready() && find("command"));
                await greet(1);
                find("remove").click();
                find("confirm").click();
                await wait("remove plugin", () => ready() && !find("card"));
            }
            el("pluginsClose").click();
            await wait("close plugins", () => !el("pluginsDialog")?.open && !el("editor").inert);
        }
        if (el("editor").hidden) {
            await pluginSmoke(false);
            el("appearance").click();
            await wait("appearance", () => el("appearanceDialog")?.open);
            input("appearanceMode","dark");
            input("appearancePalette","ocean");
            el("appearanceSave").click();
            await wait("dark", () => document.documentElement.dataset.scheme === "dark" && !el("appearanceDialog")?.open);
            el("new").click();
            await wait("created", () => !el("editor").hidden && !el("editor").inert);
            el("previewToggle").click();
            input("body", "## 预览标题\n\n**强调** $x^2$ $\\int_0^1 f(x)dx$ $\\unknownmacro{y}$\n\n- [x] 完成\n\n<img src=x onerror=alert(1)>");
            const preview = el("markdownPreview");
            await wait("live preview", () => preview.querySelector("strong")?.textContent === "强调" &&
                preview.querySelector("h2")?.textContent === "预览标题" && preview.querySelector("input:checked") &&
                !preview.querySelector("img") && preview.clientWidth > 50 && el("body").clientWidth > 50);
            await wait("Markdown MathML with unsupported source retained", () =>
                preview.querySelector(".formula-ready math msup") && preview.querySelector(".formula-ready math msubsup") &&
                preview.querySelector(".formula-fallback")?.textContent === "\\unknownmacro{y}");
            el("previewToggle").click();
            input("body", "笔记查找 笔记查找");
            document.dispatchEvent(new KeyboardEvent("keydown", {key:"f",ctrlKey:true,bubbles:true}));
            await wait("find bar", () => !el("findBar").hidden);
            input("findText","查找");
            await wait("find result", () => el("findCount").textContent.includes("1 / 2"));
            el("findNext").click();
            await wait("next match", () => el("body").selectionStart === 7 && el("body").selectionEnd === 9);
            el("findClose").click();
            input("title", "测试笔记");
            input("body", "Rust 保存到磁盘");
            await wait("saved", () => el("items").innerText.includes("测试笔记"));
            el("pop").click();
            await wait("second window refresh", () => el("body").value === "第二窗口已修改" && !el("editor").inert);
            input("body", "Rust 保存到磁盘");
            await wait("main updated", () => el("items").innerText.includes("Rust 保存到磁盘"));
            input("search", "无结果");
            await wait("empty", () => el("editor").hidden);
            input("search", "保存到");
            await wait("search", () => el("body").value === "Rust 保存到磁盘" && !el("editor").hidden);
            el("remove").click();
            await wait("trash", () => el("editor").hidden);
            el("trash").click();
            await wait("in trash", () => el("body").readOnly && !el("editor").hidden);
            el("remove").click();
            await wait("restored", () => el("editor").hidden);
            el("trash").click();
            await wait("active", () => !el("editor").hidden && !el("body").readOnly);
            input("body", "下一版");
            await wait("edit", () => el("items").innerText.includes("下一版"));
            el("history").click();
            await wait("history", () => el("versions").firstElementChild);
            el("versions").firstElementChild.click();
            await wait("version", () => el("body").value === "Rust 保存到磁盘");
        } else {
            await wait("restart", () => el("title").value === "测试笔记" && el("body").value === "Rust 保存到磁盘");
            if (document.documentElement.dataset.palette !== "ocean") throw Error("appearance not persisted");
            await pluginSmoke(true);
            const files = new DataTransfer();
            const docs = [
                {ID:"test-c", Children:[{Type:"NodeParagraph", ID:"mention-p", Children:[{Type:"NodeText",Data:"提及 test-b 的文字"}]}]},
                {ID: "test-a", Children: [{Type:"NodeParagraph", ID:"source-p", Children:[
                    {Type:"NodeText",Data:"来源前文 "},
                    {Type:"NodeTextMark",TextMarkType:"block-ref",TextMarkBlockRefID:"target-p",TextMarkTextContent:"指向段落",TextMarkBlockRefSubtype:"s"},
                    {Type:"NodeTextMark",TextMarkType:"block-ref",TextMarkBlockRefID:"missing-p",TextMarkTextContent:"未导入内容",TextMarkBlockRefSubtype:"s"}
                ]}]},
                {ID: "test-b", Children: [{Type:"NodeParagraph", ID:"target-p", Children:[{Type:"NodeText",Data:"目标段落"}]}]}
            ];
            for (const doc of docs) {
                const data = JSON.stringify({Type: "NodeDocument", Spec: "2", ...doc});
                files.items.add(new File([data], doc.ID + ".sy"));
            }
            el("files").files = files.files;
            el("files").dispatchEvent(new Event("change"));
            await wait("import", () => el("body").value === "目标段落");
            el("graph").click();
            await wait("graph", () => document.querySelector("#graphDialog .graph-open"));
            await window.graphNavigationSmoke(el,input,wait);
            el("graphGlobal").click();
            await wait("global graph", () => el("globalResults")?.children.length >= 2 && el("globalCanvas").clientWidth > 0);
            el("graphScope").value = "book";
            el("graphScope").dispatchEvent(new Event("change"));
            await wait("graph scope", () => el("globalStatus").textContent.includes("条有向引用"));
            input("graphGlobalFilter", "test-a");
            await wait("graph filter", () => el("globalResults").children.length === 1);
            el("graphSearchAll").click();
            await wait("graph query across workspace", () => el("globalResults").children.length === 1 && el("globalResults").innerText.includes("test-a"));
            el("globalResults").querySelector(".graph-open").click();
            await wait("graph jump", () => el("title").value === "test-a");
            el("graph").click();
            await wait("graph reopened", () => document.querySelector("#graphDialog[open] .graph-open"));
            document.querySelector("#graphDialog .graph-open").click();
            await wait("graph return", () => el("title").value === "test-b");
            el("links").click();
            const ref = () => document.querySelector("#referencesDialog[open] .reference-item");
            await wait("backlinks", () => ref()?.innerText.includes("test-a") && ref().innerText.includes("来源前文"));
            if (ref().dataset.sourceBlock !== "source-p" || ref().dataset.targetBlock !== "target-p") throw Error("incorrect reference endpoints");
            input("referencesSearch", "无匹配的锚文本");
            await wait("ref filter", () => !ref());
            input("referencesSearch", "指向段落");
            await wait("ref match", ref);
            ref().click();
            await wait("navigate", () => el("title").value === "test-a" && !el("editor").inert);
            el("links").click();
            await wait("outgoing references", () => document.querySelectorAll("#referencesDialog[open] .reference-item").length === 2);
            el("referencesDirection").value = "unresolved";
            el("referencesDirection").dispatchEvent(new Event("change"));
            await wait("unresolved filter", () => ref()?.dataset.targetBlock === "missing-p" && !ref().nextElementSibling);
            el("referencesDirection").value = "all";
            el("referencesDirection").dispatchEvent(new Event("change"));
            document.querySelector('.reference-item[data-target-block="target-p"]').click();
            await wait("jump to target", () => el("title").value === "test-b" && !el("editor").inert);
            el("links").click();
            await wait("reference return", ref);
            ref().click();
            await wait("jump to source", () => el("title").value === "test-a" && !el("editor").inert);
            el("blocks").click();
            await wait("open blocks", () => el("blockList").children.length === 1);
            el("insert").click();
            await wait("insert", () => el("blockList").children.length === 2);
            const area = el("fields").querySelector("textarea");
            area.value = "新增标题";
            el("level").value = "2";
            el("up").click();
            await wait("heading", () => el("blockList").firstElementChild.textContent.includes("新增标题"));
            el("blockUndo").click();
            await wait("undo", () => !el("blockEditor").inert && !el("blockList").firstElementChild.textContent.includes("新增标题") && !el("blockRedo").disabled);
            el("blockRedo").click();
            await wait("redo", () => !el("blockEditor").inert && el("blockList").firstElementChild.textContent.includes("新增标题"));
            el("blockSave").click();
            await wait("block save", () => !el("blockEditor").open && el("body").value.startsWith("## 新增标题") && el("body").readOnly);
            await wait("render heading", () => el("reader").querySelector("h2")?.textContent === "新增标题");
            const payload = new DataTransfer();
            payload.items.add(new File(["local"], "测试文档.txt"));
            el("attachment").files = payload.files;
            el("attachment").dispatchEvent(new Event("change"));
            await wait("binary attachment", () => el("reader").querySelector(".attachment")?.textContent.includes("测试文档.txt"));
            el("book").value = "1";
            el("book").dispatchEvent(new Event("change"));
            await wait("book", () => !el("tools").hidden);
            el("outline").click();
            await wait("tree", () => el("items").querySelector(".tree"));
            el("move").click();
            await wait("parents", () => el("versions").querySelector(".tree"));
            el("cancel").click();
            el("outline").click();
            await wait("recent mode", () => !el("items").querySelector(".tree"));
            el("new").click();
            await wait("new for conflict", () => el("title").value === "" && !el("editor").inert);
            input("title", "冲突测试");
            input("body", "原文");
            await wait("seed for conflict", () => el("items").innerText.includes("冲突测试"));
            let ready = false;
            channel.onmessage = () => ready = true;
            el("pop").click();
            await wait("open for conflict", () => ready);
            input("body", "本地未保存草稿");
            channel.postMessage("write");
            await wait("conflict warning", () => !el("copy").hidden && el("items").innerText.includes("最新版本"));
            if (el("body").value !== "本地未保存草稿") throw Error("lost local draft");
            el("copy").click();
            await wait("copy", () => el("title").value.includes("副本") && el("items").innerText.includes("最新版本")
                && el("items").innerText.includes("本地未保存草稿"));
            input("day","2024-02-29");
            el("daily").click();
            await wait("diary", () => el("title").value === "2024-02-29" && !el("editor").inert);
            el("blocks").click();
            await wait("diary block", () => el("blockEditor").open && el("fields").querySelector("textarea"));
            input("docBookmark","二月");
            input("blockBookmark","重点");
            input("tag","日记/闰年");
            const fragment = el("fields").querySelector("textarea");
            fragment.value = "额外的一天";
            fragment.focus();
            fragment.setSelectionRange(0,2);
            el("formats").querySelector("button").click();
            await wait("bold", () => el("reader").querySelector("strong")?.textContent === "额外" && !el("blockEditor").inert);
            el("blockSave").click();
            await wait("diary saved", () => !el("blockEditor").open && el("reader").innerText.includes("额外的一天"));
            el("bookmarks").click();
            await wait("bookmarks", () => el("dialog").open && el("versions").children.length === 2);
            el("cancel").click();
            el("tags").click();
            await wait("tag", () => el("dialog").open && el("versions").innerText.includes("日记/闰年"));
            el("versions").firstElementChild.click();
            await wait("jump", () => !el("dialog").open && el("reader").querySelector("mark"));
            el("backup").click();
            await wait("backup", () => el("message").innerText.includes(".sqlite"));
            el("add").click();
            input("name","新笔记本");
            el("confirm").click();
            await wait("new book", () => el("book").value === "2" && el("editor").hidden);
            el("book").value = "1";
            el("book").dispatchEvent(new Event("change"));
            await wait("return to book", () => !el("editor").hidden && !el("move").disabled);
            el("daily").click();
            await wait("reopen day", () => el("title").value === "2024-02-29" && !el("editor").inert);
            el("move").click();
            await wait("choose target book", () => el("dialog").open && el("moveBook")?.options.length === 2);
            el("moveBook").value = "2";
            el("moveBook").dispatchEvent(new Event("change"));
            await wait("empty destination", () => el("versions").querySelector(".tree")?.children.length === 0);
            el("versions").querySelector("button").click();
            await wait("cross book", () => el("book").value === "2" && el("items").innerText.includes("2024-02-29") && el("reader").querySelector("strong"));
            const md = new DataTransfer();
            md.items.add(new File(["## 暮色笔记\n\n一段 **加粗** 正文"], "阅读记录.md"));
            el("files").files = md.files;
            el("files").dispatchEvent(new Event("change"));
            await wait("markdown import", () => el("title").value === "阅读记录" && el("reader").querySelector("strong")?.textContent === "加粗");
            el("attributes").click();
            await wait("attributes", () => el("attributeEditor").open && el("attrTarget").options.length >= 3);
            input("attrAlias","别名一,别名二");
            input("attrMemo","桌面测试");
            el("attrSave").click();
            await wait("attribute save", () => !el("attributeEditor").open);
            el("attributes").click();
            await wait("attribute reload", () => el("attributeEditor").open && el("attrMemo").value === "桌面测试");
            el("attrClose").click();
            el("deepSearch").click();
            await wait("search panel", () => el("searchDialog")?.open);
            input("searchText","暮色笔记");
            el("searchKind").value = "NodeHeading";
            el("searchSubmit").click();
            await wait("block hit", () => el("searchResults").querySelector(".search-hit")?.dataset.block);
            el("searchResults").querySelector(".search-hit").click();
            await wait("heading jump", () => !el("searchDialog")?.open && el("reader").querySelector("h2")?.textContent === "暮色笔记");
            await window.runSearchSmoke(el,input,wait);
            el("repository").click();
            await wait("snapshot panel", () => el("repoDialog")?.open);
            const key = btoa("0123456789abcdef".repeat(2));
            input("repoSecret",key);
            input("repoConfirm",key);
            el("repoSubmit").click();
            await wait("create snapshot", () => el("repoOutput").value);
            const path = el("repoOutput").value;
            el("repoPrevious").click();
            input("repoPath",path);
            input("repoSecret",key);
            input("repoConfirm",key);
            el("repoSubmit").click();
            await wait("second generation", () => el("repoOutput").value && el("repoOutput").value !== path);
            const nextPath = el("repoOutput").value;
            el("repoRestore").click();
            input("repoPath",nextPath);
            input("repoSecret",key);
            el("repoList").click();
            await wait("history list", () => el("repoSnapshot").options.length === 3 && !el("repoSubmit").disabled);
            el("repoSnapshot").value = el("repoSnapshot").querySelector('option[data-latest="false"]').value;
            el("repoSnapshot").dispatchEvent(new Event("change"));
            input("repoSecret",key);
            el("repoSubmit").click();
            await wait("restore snapshot", () => el("repoOutput").value.includes("restored") && !el("repoSecret").value);
            el("repoClose").click();
            const data = new DataTransfer();
            const linked = "20260901123000-zzzzzzz";
            const docsToRead = [
                {ID:linked, Properties:{title:"更新后的标题"}, Children:Array.from({length:40},() => ({Type:"NodeParagraph", Data:"内链目的地"}))},
                {ID:"reader", Children:[
                    {Type:"NodeList",ListData:{Typ:1,Start:3},Children:[{Type:"NodeListItem",Children:[{Type:"NodeText",Data:"三"}]}]},
                    {Type:"NodeList",ListData:{Typ:3},Children:[{Type:"NodeListItem",Children:[{Type:"NodeTaskListItemMarker",TaskListItemChecked:true}]}]},
                    {Type:"NodeList",ListData:{Typ:3},Children:[{Type:"NodeListItem",ID:"20260901123000-taskabc",ListData:{Typ:3},Children:[
                        {Type:"NodeTaskListItemMarker",TaskListItemMarker:32},{Type:"NodeParagraph",Children:[{Type:"NodeText",Data:"检查任务"}]}
                    ]}]},
                    {Type:"NodeTextMark",TextMarkBlockRefID:linked,TextMarkBlockRefSubtype:"d",TextMarkTextContent:"旧标题"},
                    {Type:"NodeCodeBlock",CodeBlockInfo:btoa("rust"),Children:[{Type:"NodeCodeBlockCode",Data:"let i = 42;\r\nlet j = 2;"}]},
                    {Type:"NodeTextMark",TextMarkAHref:"siyuan://blocks/" + linked + "?focus=1",TextMarkTextContent:"内部链接"}
                ]}
            ];
            for (const doc of docsToRead) {
                data.items.add(new File([JSON.stringify({Type:"NodeDocument",Spec:"2",...doc})],doc.ID + ".sy"));
            }
            el("files").files = data.files;
            el("files").dispatchEvent(new Event("change"));
            await wait("task, language, order and link", () => el("reader").querySelector("li.task-item > input:disabled:checked") &&
                el("reader").querySelector('ol[start="3"]') && el("reader").querySelector('pre[data-language="rust"] > code') &&
                el("reader").querySelector(".internal-link[data-target]"));
            await wait("dynamic title", () => !el("editor").inert && el("reader").querySelector(".reference:not(.internal-link)")?.textContent === "更新后的标题");
            el("findOpen").click();
            await wait("find bar open", () => !el("findBar").hidden);
            input("findText", "检查任务");
            await wait("find in structured document", () => el("findBar").dataset.match === "检查任务");
            el("findClose").click();
            const task = () => el("reader").querySelector('li[data-block="20260901123000-taskabc"] input');
            task().click();
            await wait("check task", () => task()?.checked && !task().disabled && !el("editor").inert);
            task().click();
            await wait("uncheck task", () => task() && !task().checked && !task().disabled && !el("editor").inert);
            input("title", "保留换行和结构");
            document.dispatchEvent(new KeyboardEvent("keydown", {key:"s",ctrlKey:true}));
            await wait("save title only", () => el("items").innerText.includes("保留换行和结构") && el("status").innerText.includes("已保存"));
            el("reader").querySelector(".internal-link").click();
            await wait("internal jump", () => el("title").value === "更新后的标题" && !el("editor").inert);
            if (el("reader").scrollTop !== 0) throw Error("document link should open at top");
            input("search", "siyuan://blocks/20260901123000-taskabc?focus=1");
            el("search").dispatchEvent(new KeyboardEvent("keydown", {key:"Enter", bubbles:true}));
            await wait("pasted block link", () => el("title").value === "保留换行和结构" && task() && !el("search").value && !el("editor").inert);
            const invoke = action => window.__TAURI__.core.invoke("dispatch", {action});
            const linkedNote = await invoke({op:"open_link",link:"siyuan://blocks/20260901123000-taskabc"});
            const saved = await invoke({op:"get",id:linkedNote.id});
            if (!saved.structured || !saved.body.includes("42;\r\nlet j")) throw Error("body line endings lost");
            const importFile = (name, text) => {
                const payload = new DataTransfer();
                payload.items.add(new File([text],name));
                el("files").files = payload.files;
                el("files").dispatchEvent(new Event("change"));
            };
            importFile("收支.md","| 类别 | 金额 |\n| --- | ---: |\n| 办公 | 15 |");
            const firstCell = () => el("reader").querySelector("table td");
            await wait("table alignment", () => !el("editor").inert && firstCell()?.nextElementSibling?.style.textAlign === "right");
            el("blocks").click();
            const cell = (row,col) => document.querySelector('#tableEdit input[data-row="' + row + '"][data-column="' + col + '"]');
            const tableReady = () => el("blockEditor").open && !el("blockEditor").inert;
            await wait("table loaded", () => tableReady() && cell(1,0)?.value === "办公");
            cell(1,0).value = "办公设备";
            cell(1,0).dispatchEvent(new Event("input"));
            const align = document.querySelector('#tableEdit select[data-column="0"]');
            align.value = "2";
            align.dispatchEvent(new Event("change"));
            el("tableAppendRow").click();
            await wait("table row and cell", () => tableReady() && cell(2,0) && firstCell()?.textContent === "办公设备" && firstCell().style.textAlign === "center");
            el("blockUndo").click();
            await wait("undo table batch", () => tableReady() && cell(1,0)?.value === "办公" && !cell(2,0));
            el("blockRedo").click();
            await wait("redo table batch", () => tableReady() && cell(1,0)?.value === "办公设备" && cell(2,0));
            el("tableAppendColumn").click();
            await wait("append column", () => tableReady() && cell(2,2));
            const confirmBefore = window.confirm;
            try {
                window.confirm = () => true;
                document.querySelector('#tableEdit [data-delete-column="2"]').click();
                await wait("remove column", () => tableReady() && cell(2,1) && !cell(2,2));
                document.querySelector('#tableEdit [data-delete-row="2"]').click();
                await wait("remove row", () => tableReady() && cell(1,1) && !cell(2,1));
            } finally { window.confirm = confirmBefore; }
            el("insertTable").click();
            await wait("create table", () => tableReady() && cell(2,2) && el("reader").querySelectorAll("table").length === 2);
            el("blockSave").click();
            await wait("close table", () => !el("blockEditor").open);
            // Convert a structured plain title into native inline marks.
            el("editTitle").click();
            await wait("open title", () => el("titleEditor")?.open && el("titlePartText").value === "收支");
            el("titleFormats").querySelector('[data-style="strong"]').click();
            el("titleAdd").click();
            input("titlePartText"," / 预算 & <明细>");
            el("titleSave").click();
            await wait("style plain title", () => !el("titleEditor").open && el("richTitle").querySelector("strong")?.textContent === "收支" &&
                el("richTitle").textContent === "收支 / 预算 & <明细>" && el("title").hidden);
            const headingSource = [
                {Type:"NodeText",Data:"本周 "},
                {Type:"NodeTextMark",TextMarkType:"strong",TextMarkTextContent:"任务"},
                {Type:"NodeTextMark",TextMarkType:"block-ref",TextMarkBlockRefID:linked,TextMarkBlockRefSubtype:"d",TextMarkTextContent:"旧锚"}
            ];
            const sourceText = "- 预算\n- **项目**";
            const richDoc = {
                ID:"20261025000000-richdoc", Type:"NodeDocument", Spec:"7", Properties:{title:"缓存"},
                DocumentTitle:{spec:1,format:"inline-ast",content:JSON.stringify(headingSource)},
                Children:[{Type:"NodeTable",ID:"20261025000000-richtbl",Properties:{"custom-sy-table-rich":"1"},
                    Children:[{Type:"NodeTableRow",Children:[
                        {Type:"NodeTableCell",Data:"td",TableCellRich:{spec:1,format:"kramdown",content:sourceText},
                            Children:[{Type:"NodeText",Data:"预算 项目"}]}
                    ]}]
                }]
            };
            importFile(richDoc.ID+".sy",JSON.stringify(richDoc));
            const titleLink = () => el("richTitle").querySelector("button.reference[data-target]");
            await wait("rich title and dynamic anchor", () => !el("editor").inert && titleLink()?.textContent === "更新后的标题" &&
                el("flatten").hidden && el("reader").querySelector(".rich-cell .rich-projection")?.textContent === "预算 项目");
            el("reader").querySelector(".rich-source-open").click();
            await wait("rich cell source", () => el("richSourceDialog")?.open && el("richSourceText").textContent === sourceText);
            el("richSourceClose").click();
            el("blocks").click();
            await wait("rich cell guarded", () => tableReady() && el("tableReadonly") && !el("tableEdit") && el("deleteBlock").disabled);
            el("blockSave").click();
            await wait("close rich blocks", () => !el("blockEditor").open);
            el("editTitle").click();
            await wait("open rich title", () => el("titleEditor").open && el("titlePartText").value === "本周 ");
            input("titlePartText","下周 ");
            el("titleSave").click();
            await wait("keep rich reference", () => !el("titleEditor").open && el("richTitle").textContent === "下周 任务更新后的标题");
            titleLink().click();
            await wait("title reference navigation", () => !el("editor").inert && el("richTitle").hidden && !el("title").hidden && el("title").value === "更新后的标题");
            if (window.testOCR) {
                // The binary fixture has no matching text in its filename,
                // document, source structure or Markdown projection.
                const payload = new DataTransfer();
                const bytes = Uint8Array.from(atob(window.testOCR), c => c.charCodeAt(0));
                payload.items.add(new File([bytes],"scan.png",{type:"image/png"}));
                el("attachment").files = payload.files;
                el("attachment").dispatchEvent(new Event("change"));
                const openImage = () => el("reader").querySelector(".ocr-open");
                await wait("OCR image load", () => !el("editor").inert && openImage());
                openImage().click();
                const language = code => document.querySelector('#ocrLanguages input[value="'+code+'"]');
                await wait("installed OCR models", () => language("chi_sim")?.checked && language("eng") && !el("ocrRecognize").disabled);
                language("eng").click();
                el("ocrRecognize").click();
                await wait("recognize Chinese and English", () => el("ocrText").value === "本地图片文字识别\nOBOBSANG 90731");
                input("ocrText",el("ocrText").value+"\n图片校对记录");
                el("ocrSave").click();
                await wait("save OCR cache", () => !el("ocrDialog").open);
                openImage().click();
                await wait("saved OCR text", () => el("ocrDialog").open && el("ocrText").value.endsWith("图片校对记录"));
                el("ocrCancel").click();
                input("search","90731");
                await wait("OCR list search", () => !el("editor").inert && el("items").children.length === 1 && el("items").textContent.includes("更新后的标题"));
                el("deepSearch").click();
                await wait("OCR block search", () => el("searchDialog")?.open && el("searchDialog").innerText.includes("90731"));
                el("searchClose").click();
                input("search","");
                await wait("clear OCR search", () => !el("editor").inert && el("items").children.length > 1);
            }
            {
                const read = selector => el("reader").querySelector(selector);
                const ready = () => el("blockEditor").open && !el("blockEditor").inert && !el("mathDialog").open;
                const inline = () => [...el("fields").querySelectorAll('textarea[data-math="inline"]')];
                const display = () => el("fields").querySelector('textarea[data-math="block"]');
                const fraction = "\\frac{a}{b}";
                importFile("数学排版.md", "前🌱甲 **乙丙** x^2 和 $a < b$。\n\n$$\n" + fraction + "\n$$");
                await wait("Markdown inline and display MathML", () => el("title").value === "数学排版" && !el("editor").inert &&
                    read(".formula-inline.formula-ready math") && read(".formula-display.formula-ready math mfrac"));
                async function source(selector, expected) {
                    read(selector).click();
                    await wait("formula source " + expected, () => el("formulaDialog")?.open && el("formulaSource").textContent === expected);
                    el("formulaClose").click();
                    await wait("close formula source", () => !el("formulaDialog"));
                }
                await source(".formula-inline", "a < b");
                await source(".formula-display", fraction);
                el("findOpen").click();
                input("findText","\\frac");
                await wait("find LaTeX after rendering", () => el("findCount").textContent === "1 / 1" &&
                    el("findBar").dataset.match === "\\frac" && el("findOverlay")?.childElementCount > 0);
                el("findClose").click();
                el("blocks").click();
                const span = index => document.querySelector('#inlineRanges .inlineRange > span[data-index="' + index + '"]');
                await wait("decoded formula and format preview", () => ready() && inline()[0]?.value === "a < b" &&
                    span(0)?.textContent === "前🌱甲 " && span(1)?.textContent === "乙丙");
                // Select from a plain leaf after a UTF-16 surrogate pair into a bold leaf.
                const range = document.createRange();
                range.setStart(span(0).firstChild, "前🌱".length);
                range.setEnd(span(1).firstChild, 1);
                window.getSelection().removeAllRanges();
                window.getSelection().addRange(range);
                el("formats").querySelector('[data-style="u"]').click();
                await wait("underline across fragments", () => ready() && !el("blockUndo").disabled &&
                    [...el("reader").querySelectorAll("u")].map(node => node.textContent).join("") === "甲 乙");
                el("blockUndo").click();
                await wait("undo across fragments", () => ready() && !el("blockRedo").disabled && !read("u") && read("strong")?.textContent === "乙丙");

                const plain = [...el("fields").querySelectorAll("textarea")].find(area => area.value.includes("x^2"));
                const offset = plain.value.indexOf("x^2");
                plain.focus();
                plain.setSelectionRange(offset, offset + 3);
                el("convertMath").click();
                await wait("convert selection to inline formula", () => ready() && inline().length === 2 && inline()[0].value === "x^2");
                el("appendMath").click();
                input("mathSource","m+n");
                await wait("inline formula preview", () => el("mathDialog").open && el("mathPreview").querySelector(".formula-ready math"));
                el("mathCancel").click();
                await wait("protect inline draft", () => !el("mathDecision").hidden);
                el("mathContinue").click();
                if (el("mathSource").value !== "m+n") throw Error("lost formula draft");
                el("mathConfirm").click();
                await wait("append inline formula", () => ready() && inline()[2]?.value === "m+n");
                inline()[2].value = "m < n";
                inline()[2].dispatchEvent(new Event("input"));
                el("blockCommit").click();
                await wait("edit inline formula", () => ready() && inline()[2]?.value === "m < n" && el("blockList").firstElementChild.textContent.includes("m < n"));
                el("insertMath").click();
                input("mathSource","r^2");
                el("mathConfirm").click();
                await wait("insert formula block", () => ready() && display()?.value === "r^2" && el("blockList").children.length === 3);
                display().value = "\\sqrt{z}";
                display().dispatchEvent(new Event("input"));
                el("blockSave").click();
                await wait("save edited formula block", () => !el("blockEditor").open &&
                    el("reader").querySelectorAll(".formula-ready math").length === 5 && read(".formula-display math msqrt"));
                await source(".formula-display", "\\sqrt{z}");
            }
            const notebookSources = [];
            if (window.testTemplates) {
                el("workspace").click();
                input("name", window.testTemplates);
                el("confirm").click();
                await wait("template workspace", () => !el("editor").inert && !el("dialog").open && !el("templates").hidden);
                notebookSources.push(el("book").value);
                el("templates").click();
                await wait("template list", () => el("dialog").open && el("versions").innerText.includes("会议.md"));
                el("versions").querySelector("button").click();
                await wait("template preview", () => document.querySelector(".template-preview")?.innerText.includes("讨论事项"));
                el("versions").querySelector("button").click();
                await wait("template creation", () => !el("editor").inert && el("title").value === "会议" && el("body").readOnly && el("reader").innerText.includes("讨论事项"));
                el("cards").click();
                await wait("flashcards", () => el("cardBrowser")?.open && el("cardBlock")?.options.length > 1);
                el("cardBlock").selectedIndex = 1;
                el("cardBlock").dispatchEvent(new Event("change"));
                el("cardAdd").click();
                await wait("first card", () => document.querySelector(".cardEntry")?.innerText.includes("讨论事项"));
                el("cardReview").click();
                await wait("review prompt", () => el("cardReveal") && document.querySelector(".cardAnswer").hidden);
                el("cardReveal").click();
                document.querySelector('[data-rating="good"]').click();
                await wait("scored", () => document.querySelector(".cardEntry") && el("cardReview").disabled &&
                    el("cardBrowser").innerText.includes("下次复习"));
                el("cardRefresh").click();
                await wait("study queue refresh", () => !el("cardBrowser").inert &&
                    el("cardBrowser").innerText.includes("已更新复习队列"));
                const end = new Date();
                end.setHours(24,0,0,0);
                // A learning step that rolls into tomorrow cannot be taken early today.
                if (end.getTime() - Date.now() > 15 * 60 * 1000) {
                    await wait("learn ahead available", () => !el("cardEarly").hidden && el("cardReview").disabled);
                    el("cardEarly").click();
                    await wait("learn ahead answer hidden", () => el("cardReveal") && document.querySelector(".cardAnswer").hidden);
                    el("cardReveal").click();
                    document.querySelector('[data-rating="good"]').click();
                    await wait("graduate from learning", () => document.querySelector(".cardEntry") &&
                        !el("cardBrowser").inert && el("cardReview").disabled && el("cardEarly").hidden &&
                        el("cardBrowser").innerText.includes("下次复习"));
                }
                document.querySelector(".cardEntry").click();
                await wait("card jump", () => !el("cardBrowser")?.open && el("reader").innerText.includes("讨论事项"));
                el("localSync").click();
                await wait("local sync", () => el("localSyncDialog")?.open);
                input("localSyncPath",window.testTemplates);
                el("localSyncPreview").click();
                await wait("preview", () => el("localSyncStatus").innerText.includes("未变化") && el("localSyncApply").disabled);
                el("localSyncClose").click();
            }
            if (window.testLocalSync) await window.runSyncSmoke(el,input,wait);
            if (window.testGuide) {
                el("workspace").click();
                el("name").value = window.testGuide;
                el("confirm").click();
                await wait("workspace", () => !el("editor").inert && !el("dialog").open && el("book").value !== "1" && el("items").querySelector(".tree"));
                notebookSources.push(el("book").value);
                el("resources").click();
                const authors = () => [...el("versions").querySelectorAll("button")].find(b => b.textContent.includes("20240208155809-en6nazm"));
                await wait("resources", authors);
                el("inspectAssets").click();
                await wait("referenced assets", () => document.querySelector('#assetMatches [data-status="referenced"]'));
                el("assetReportClose").click();
                authors().click();
                await wait("table", () => el("database").open && el("tableRows").children.length === 2);
                const initialView = el("tableView").value;
                input("tableViewName", "备用表格");
                el("tableAddView").click();
                await wait("new table view", () => !el("database").inert && el("tableView").selectedOptions[0].textContent === "备用表格");
                const createdView = el("tableView").value;
                input("tableViewName", "另一张表");
                el("tableRenameView").click();
                await wait("renamed view", () => !el("database").inert && el("tableView").selectedOptions[0].textContent === "另一张表");
                el("tableView").value = initialView;
                el("tableView").dispatchEvent(new Event("change"));
                await wait("select old view", () => !el("database").inert && el("tableView").value === initialView);
                el("tableHeads").querySelector("button").click();
                input("tableFilter", "刘慈欣");
                await wait("filtered", () => el("tableRows").children.length === 1);
                const cell = el("tableRows").querySelector("input");
                cell.value = "桌面端验证";
                cell.dispatchEvent(new Event("input"));
                el("tableView").value = createdView;
                el("tableView").dispatchEvent(new Event("change"));
                await wait("view selection protected", () => el("tableView").value === initialView && el("tableError").textContent);
                el("tableSave").click();
                await wait("table saved", () => !el("database").open);
                authors().click();
                await wait("reopen", () => el("database").open &&
                    [...el("tableRows").querySelectorAll("input")].some(i => i.value === "桌面端验证"));
                input("tableNewTitle","新增作家");
                el("tableAddRow").click();
                await wait("detached row", () => el("tableRows").children.length === 3 &&
                    [...el("tableRows").querySelectorAll("input")].some(i => i.value === "新增作家"));
                el("tableClose").click();
                const novels = [...el("versions").querySelectorAll("button")].find(b => b.textContent.includes("20240208155918-uylgwbj"));
                novels.click();
                await wait("book table", () => el("database").open && !el("database").inert);
                el("tableView").value = "20250615173530-5yn6s87";
                el("tableView").dispatchEvent(new Event("change"));
                const gallery = () => document.querySelectorAll("#galleryCards .gallery-card");
                await wait("gallery", () => gallery().length === 3 && !el("database").inert);
                const coverReady = () => [...document.querySelectorAll("#galleryCards .gallery-cover img")].some(img => img.naturalWidth > 0);
                await wait("load local card cover",coverReady);
                input("tableFilter", "三体");
                await wait("filter gallery", () => gallery().length === 1 && coverReady());
                el("tableClose").click();
                el("cancel").click();
                await wait("release gallery images", () => !document.querySelector("#galleryCards .gallery-cover img"));
                const dbNote = () => [...el("items").querySelectorAll("button")].find(b => b.textContent === "数据库");
                const avBlock = () => el("reader").querySelector('button[data-block="20240208155914-zazoj5v"]');
                await wait("database guide in tree", dbNote);
                dbNote().click();
                await wait("database block button", () => avBlock() && !el("editor").inert);
                avBlock().click();
                await wait("default block gallery", () => el("database").open && el("tableRemember").disabled &&
                    !el("tableRemember").hidden && gallery().length === 3 && coverReady());
                const tableID = "20240208155918-7wjzu7p";
                const choice = () => el("tableRows").querySelector("button.av-choice[data-kind=mSelect]");
                el("tableView").value = tableID;
                el("tableView").dispatchEvent(new Event("change"));
                await wait("switch block view", () => choice() && !el("database").inert && !el("tableRemember").disabled);
                el("tableRemember").click();
                await wait("persist block view", () => !el("database").inert && el("tableRemember").disabled);
                el("tableClose").click();
                avBlock().click();
                await wait("reopen document preference", () => el("database").open && !el("database").inert &&
                    el("tableView").value === tableID && choice()?.textContent === "科幻");
                choice().click();
                await wait("edit multiple choice", () => el("avChoiceDialog")?.open);
                el("avChoiceClear").click();
                el("avChoiceApply").click();
                await wait("choice draft", () => !el("tableSave").disabled && choice().classList.contains("modified"));
                el("tableSave").click();
                await wait("save empty choices", () => !el("database").open);
                avBlock().click();
                await wait("open empty choice", () => el("database").open && choice()?.classList.contains("empty"));
                choice().click();
                await wait("select field again", () => el("avChoiceDialog")?.open);
                el("avChoiceOptions").querySelector("input").click();
                el("avChoiceApply").click();
                await wait("restored choice", () => choice().textContent === "科幻" && !el("tableSave").disabled);
                el("tableSave").click();
                await wait("save restored choices", () => !el("database").open);
                await window.runGroupSmoke(el,input,wait);
                await window.runFilterSmoke(el,input,wait);
                await window.runNestedFilterSmoke(el,input,wait);
                await window.runDateSmoke(el,input,wait);
                await window.runOptionSmoke(el,input,wait);
                await window.runRelationSmoke(el,input,wait);
                await window.runVisualSmoke(el,input,wait);
                await window.runFormulaSmoke(el,input,wait);
                await window.runCreateDatabaseSmoke(el,input,wait);
                await window.runManageViewSmoke(el,input,wait);
                await window.runFieldChangeSmoke(el,input,wait);
                const icons = [...el("items").querySelectorAll("button")].find(b => b.textContent === "图标");
                icons.click();
                await wait("open icon note", () => el("title").value === "图标" && el("reader").querySelector("article"));
                const image = [...el("reader").querySelectorAll("span")].find(s => s.textContent.includes("assets/custom-icon1"));
                image?.scrollIntoView();
                await wait("local image", () => [...el("reader").querySelectorAll("img")].some(img => img.naturalWidth > 0));
            }
            await window.runParagraphSmoke(el,input,wait);
            await window.runNestedSmoke(el,wait);
            await window.runTagSmoke(el,input,wait);
            await window.runTableSpanSmoke(el,input,wait);
            await window.runLiveSmoke(el,wait);
            await window.runClipboardSmoke(el,wait);
            await window.runOutlineSmoke(el,wait);
            await window.runInlineObjectSmoke(el,wait);
            await window.runSlashSmoke(el,wait);
            await window.runSourceSmoke(el,wait);
            await window.runCrossSmoke(el,wait);

            const headingFixture = {
                ID:"20261213000000-outline", Type:"NodeDocument", Spec:"2",
                Properties:{title:"标题编号展示","custom-sy-heading-number":"true"},
                Children:[1,3,2,1].map((HeadingLevel,i) => ({
                    ID:"2026121300000" + (i + 1) + "-number" + i, Type:"NodeHeading", HeadingLevel,
                    Children:[{Type:"NodeText",Data:"小节" + i}]
                }))
            };
            const outlineFiles = new DataTransfer();
            outlineFiles.items.add(new File([JSON.stringify(headingFixture)],headingFixture.ID + ".sy"));
            el("files").files = outlineFiles.files;
            el("files").dispatchEvent(new Event("change"));
            await wait("numbered headings", () => !el("editor").inert &&
                el("title").value === headingFixture.Properties.title && el("headings").options.length === 5);
            for (const [i,num] of ["1","1.1","1.2","2"].entries()) {
                const node = el("reader").querySelector('[data-block="' + headingFixture.Children[i].ID + '"]');
                const label = el("headings").options[i+1].text;
                if (node?.dataset.headingNumber !== num || node.textContent !== "小节" + i ||
                    label !== num + " 小节" + i || ["", "none","normal"].includes(getComputedStyle(node,"::before").content)) {
                    throw Error("outline numbering " + i + " " + label + " / " + node?.outerHTML);
                }
            }
            el("headings").value = "2";
            el("headings").dispatchEvent(new Event("change"));
            if (el("headings").value !== "") throw Error("outline jump failed");
            await window.runNotebookSmoke(el,input,wait,notebookSources);
        }
        await finish("");
    } catch (e) {
        await finish(String(e));
    }
})();
