import {markdownTransfer} from "./md-tree.js";
// The preview exposes a manifest, never live HTML. Every scope change
// clears selected resources, including when a pending IPC finishes late.
export function selection(plan, indices, links, toc) {
    const images = [...new Set(indices)];
    let total = 0;
    for (const index of images) {
        if (!Number.isInteger(index) || !plan.images[index]) throw Error("请重新预览图片。");
        const item = plan.images[index];
        total += item.bytes * item.count;
    }
    if (total > 24 * 1024 * 1024) throw Error("按出现次数计，所选图片超过 24 MiB。");
    return {tree:plan.tree,token:plan.token,images,links:links && plan.domains.length > 0,toc};
}

export async function exportDocument(api, key, trash) {
    const panel = document.createElement("dialog");
    panel.id = "webExport";
    panel.setAttribute("aria-labelledby","exportHeading");
    panel.innerHTML = `
        <h2 id="exportHeading">导出文档</h2>
        <label class="webFormat">格式
            <select id="webFormat">
                <option value="html">离线网页 · HTML</option>
                <option value="md">Markdown · MD</option>
                <option value="mdzip">Markdown 文档树与附件 · ZIP</option>
            </select>
        </label>
        <div id="webOptions">
            <div class="webChecks">
                <label><input type="checkbox" id="webTree"> 包含未回收的子文档</label>
                <label><input type="checkbox" id="webToc" checked> 生成目录</label>
            </div>
            <section id="webManifest" hidden>
                <details id="webPages"><summary></summary><ol></ol></details>
                <details id="webImages" hidden><summary></summary>
                    <p>只嵌入勾选的图片。JPEG 可能含拍摄信息。分享前请确认。</p><div></div>
                </details>
                <label id="webExternal"><input type="checkbox" id="webLinks"> 允许点击外部网页链接</label>
                <p id="webDomains"></p>
                <p id="webWarnings"></p>
            </section>
        </div>
        <p id="webStatus" role="status" aria-live="polite"></p>
        <div class="webButtons"><button type="button" id="webCancel">取消</button>
        <button type="button" id="webSave" disabled>导出</button></div>`;
    const $ = name => panel.querySelector("#"+name);
    const format = $("webFormat"), tree = $("webTree"), toc = $("webToc"), links = $("webLinks");
    const status = $("webStatus"), save = $("webSave"), cancel = $("webCancel");
    const pages = $("webPages"), images = $("webImages");
    let saved, plan, generation = 0, busy = false;
    function problem(err) {
        status.classList.add("webError");
        status.textContent = String(err);
    }
    const indices = () => Array.from(images.querySelectorAll("input:checked"), el=>Number(el.value));
    function update() {
        if (busy || !plan) return;
        try {
            const options = selection(plan, indices(), links.checked, toc.checked);
            status.classList.remove("webError");
            status.textContent = `单个 HTML 文件 · ${plan.pages.length} 篇文档 · 已选 ${options.images.length} 项图片`;
            save.disabled = false;
        } catch (error) {
            problem(error);
            save.disabled = true;
        }
    }
    function show() {
        pages.querySelector("summary").textContent = `文档清单 · ${plan.pages.length} 篇 · ${plan.formulas} 条公式`;
        pages.querySelector("ol").replaceChildren(...plan.pages.map((page,index)=>{
            const li = document.createElement("li");
            li.textContent = `${index+1}. ${"› ".repeat(Math.min(4,page.depth))}${page.title} · ${page.headings} 个标题`;
            return li;
        }));
        pages.open = plan.pages.length <= 3;
        images.hidden = plan.images.length === 0;
        images.querySelector("summary").textContent = `可嵌入图片 · ${plan.images.length} 项`;
        images.querySelector("div").replaceChildren(...plan.images.map((file,index)=>{
            const label = document.createElement("label");
            const input = document.createElement("input");
            input.type = "checkbox";
            input.value = String(index);
            const info = document.createElement("span");
            info.textContent = `${file.path} · 第 ${file.document+1} 篇 · ${file.scope} · ${Math.ceil(file.bytes/1024)} KiB × ${file.count}`;
            label.append(input, info);
            return label;
        }));
        images.open = plan.images.length <= 4;
        $("webExternal").hidden = plan.domains.length === 0;
        $("webDomains").textContent = plan.domains.join(" · ");
        const notices = [];
        if (plan.unresolved) notices.push(`${plan.unresolved} 处范围外或不明确的引用保留锚文本`);
        if (plan.blocked) notices.push(`${plan.blocked} 处附件或链接仅显示文字`);
        if (plan.simplified) notices.push(`${plan.simplified} 处富表格或交互内容简化展示`);
        if (plan.formulas) notices.push("无法排版的公式显示源码");
        $("webWarnings").textContent = notices.join("。");
        $("webManifest").hidden = false;
        update();
    }
    async function preview() {
        const current = ++generation;
        const scope = tree.checked;
        plan = null;
        links.checked = false;
        $("webManifest").hidden = true;
        $("webOptions").hidden = format.value !== "html";
        status.classList.remove("webError");
        save.textContent = format.value === "mdzip" ? "选择范围" : "导出";
        if (format.value === "mdzip") {
            status.textContent = "导出为可解压的 Markdown 目录，可选子文档和本地附件。";
            save.disabled = trash;
            return;
        }
        if (format.value === "md") {
            status.textContent = "仅导出当前文档的 Markdown 文本，不附带资源文件。";
            save.disabled = false;
            return;
        }
        save.disabled = true;
        status.textContent = "正在核对文档和本地图片…";
        try {
            const result = await api("preview_html",{...key,tree:scope});
            if (generation !== current) return;
            plan = {...result,tree:scope};
            show();
        } catch (error) {
            if (current === generation) problem(error);
        }
    }
    save.onclick = async () => {
        if (busy || save.disabled) return;
        if (format.value === "mdzip") {
            saved = "mdzip";
            panel.close();
            return;
        }
        busy = true;
        save.disabled = cancel.disabled = format.disabled = $("webOptions").inert = true;
        status.textContent = "正在生成文件…";
        try {
            saved = format.value === "md" ? await api("export",{id:key.id,original:false}) :
                await api("export_html",{...key,options:selection(plan,indices(),links.checked,toc.checked)});
            panel.close();
        } catch(error) {
            busy = false;
            cancel.disabled = format.disabled = $("webOptions").inert = false;
            problem(error);
        }
    };
    panel.oncancel = event => { if (busy) event.preventDefault(); };
    cancel.onclick = () => { if (!busy) panel.close(); };
    if (trash) {
        format.options[0].disabled = format.options[2].disabled = true;
        format.value = "md";
    }
    format.onchange = tree.onchange = preview;
    images.onchange = links.onchange = toc.onchange = update;
    document.body.append(panel);
    try {
        const closed = new Promise(resolve=>panel.onclose = resolve);
        panel.showModal();
        preview();
        await closed;
        return saved === "mdzip" ? markdownTransfer(api,{key}) : saved;
    } finally {
        generation++;
        panel.remove();
    }
}
