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
        throw Error(label + " / " + el("status").innerText + " / " + el("message").innerText);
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
        if (el("editor").hidden) {
            el("new").click();
            await wait("created", () => !el("editor").hidden && !el("editor").inert);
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
            const files = new DataTransfer();
            const docs = [
                {ID: "test-a", Children: [{Type: "NodeTextMark", TextMarkBlockRefID: "test-b"}]},
                {ID: "test-b", Children: [{Type: "NodeText", Data: "目标段落"}]}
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
            document.querySelector("#graphDialog .graph-open").click();
            await wait("graph jump", () => el("title").value === "test-a");
            el("graph").click();
            await wait("graph reopened", () => document.querySelector("#graphDialog[open] .graph-open"));
            document.querySelector("#graphDialog .graph-open").click();
            await wait("graph return", () => el("title").value === "test-b");
            el("links").click();
            await wait("backlinks", () => el("versions").innerText.includes("test-a"));
            el("versions").firstElementChild.click();
            await wait("navigate", () => el("title").value === "test-a");
            el("blocks").click();
            await wait("open blocks", () => el("blockList").children.length === 1);
            el("insert").click();
            await wait("insert", () => el("blockList").children.length === 2);
            const area = el("fields").querySelector("textarea");
            area.value = "新增标题";
            el("level").value = "2";
            el("up").click();
            await wait("heading", () => el("blockList").firstElementChild.textContent.includes("新增标题"));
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
            el("repository").click();
            await wait("snapshot panel", () => el("repoDialog")?.open);
            const key = btoa("0123456789abcdef".repeat(2));
            input("repoSecret",key);
            input("repoConfirm",key);
            el("repoSubmit").click();
            await wait("create snapshot", () => el("repoOutput").value);
            const path = el("repoOutput").value;
            el("repoRestore").click();
            input("repoPath",path);
            input("repoSecret",key);
            el("repoSubmit").click();
            await wait("restore snapshot", () => el("repoOutput").value.includes("restored") && !el("repoSecret").value);
            el("repoClose").click();
            if (window.testTemplates) {
                el("workspace").click();
                input("name", window.testTemplates);
                el("confirm").click();
                await wait("template workspace", () => !el("dialog").open && !el("templates").hidden);
                el("templates").click();
                await wait("template list", () => el("dialog").open && el("versions").innerText.includes("会议.md"));
                el("versions").querySelector("button").click();
                await wait("template preview", () => document.querySelector(".template-preview")?.innerText.includes("讨论事项"));
                el("versions").querySelector("button").click();
                await wait("template creation", () => el("title").value === "会议" && el("body").value.includes("讨论事项"));
            }
            if (window.testGuide) {
                el("workspace").click();
                el("name").value = window.testGuide;
                el("confirm").click();
                await wait("workspace", () => !el("dialog").open && el("book").value !== "1" && el("items").querySelector(".tree"));
                el("resources").click();
                const authors = () => [...el("versions").querySelectorAll("button")].find(b => b.textContent.includes("20240208155809-en6nazm"));
                await wait("resources", authors);
                authors().click();
                await wait("table", () => el("database").open && el("tableRows").children.length === 2);
                el("tableHeads").querySelector("button").click();
                input("tableFilter", "刘慈欣");
                await wait("filtered", () => el("tableRows").children.length === 1);
                const cell = el("tableRows").querySelector("input");
                cell.value = "桌面端验证";
                cell.dispatchEvent(new Event("input"));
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
                el("cancel").click();
                const icons = [...el("items").querySelectorAll("button")].find(b => b.textContent === "图标");
                icons.click();
                await wait("open icon note", () => el("title").value === "图标" && el("reader").querySelector("article"));
                const image = [...el("reader").querySelectorAll("span")].find(s => s.textContent.includes("assets/custom-icon1"));
                image?.scrollIntoView();
                await wait("local image", () => [...el("reader").querySelectorAll("img")].some(img => img.naturalWidth > 0));
            }
        }
        await finish("");
    } catch (e) {
        await finish(String(e));
    }
})();
