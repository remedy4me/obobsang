const formats = [
    ["strong","粗体"], ["em","斜体"], ["u","下划线"],
    ["s","删除线"], ["code","代码"], ["mark","高亮"]
];
const supported = new Set(formats.map(([name]) => name));
const pageSize = 16;

function existing(part) {
    const styles = [...part.styles];
    return {
        original:part, text:part.text, styles,
        editable:part.editable && styles.every(name => supported.has(name))
    };
}

function newPart() {
    return {text:"",styles:[],editable:true};
}

function edit(part) {
    if (!part.editable) return null;
    const {original,text,styles} = part;
    if (!original) return text ? {text,styles} : null;
    if (text === original.text && (!text || (styles.length === original.styles.length &&
        styles.every(name => original.styles.includes(name))))) return null;
    return {index:original.index,text,styles:text ? styles : []};
}

function snippet(text,limit) {
    // Preserve non-BMP characters at the preview boundary.
    if (text.length <= limit) return text;
    const head = Array.from(text.slice(0,limit*2+1));
    return head.slice(0,limit).join("") + (head.length > limit ? "…" : "");
}

export function titleEditor(api,afterSave) {
    const panel = document.createElement("dialog");
    panel.id = "titleEditor";
    panel.setAttribute("aria-labelledby","titleEditorName");
    panel.innerHTML = `
        <div class="row">
            <h3 id="titleEditorName">编辑文档标题</h3>
            <button id="titleCancel">关闭</button>
        </div>
        <div id="titlePreview" aria-label="标题预览"></div>
        <div id="titleWorkspace">
            <div>
                <div class="row">
                    <span id="titlePage"></span>
                    <button id="titlePrev" aria-label="上一组片段">←</button>
                    <button id="titleNext" aria-label="下一组片段">→</button>
                </div>
                <nav id="titleParts" aria-label="标题片段"></nav>
                <button id="titleAdd">＋ 追加文字</button>
            </div>
            <div>
                <label id="titlePartLabel" for="titlePartText"></label>
                <div id="titleFormats" role="group" aria-label="当前片段格式"></div>
                <textarea id="titlePartText" rows="4" placeholder="输入标题文字"></textarea>
                <p id="titlePartHint"></p>
            </div>
        </div>
        <p id="titleError" role="alert"></p>
        <textarea hidden id="titleDraft" rows="3" readonly aria-label="草稿文字，供复制"></textarea>
        <div id="titleDecision" hidden>
            <span>放弃尚未保存的标题修改？</span>
            <button id="titleContinue">继续编辑</button>
            <button id="titleDiscard">放弃修改</button>
        </div>
        <div class="row" id="titleActions">
            <span id="titleSummary" role="status"></span>
            <button id="titleSave" title="Ctrl / ⌘ + S">保存标题</button>
        </div>`;
    document.body.append(panel);
    const $ = id => panel.querySelector("#"+id);
    const area = $("titlePartText");
    const save = $("titleSave");
    const list = $("titleParts");
    const preview = $("titlePreview");
    let key, parts = [], current = 0, pending = false, saved = false;

    function changes() {
        return parts.map(edit).filter(Boolean);
    }

    function paint() {
        const entries = parts.filter(p => p.text || !p.editable);
        preview.replaceChildren();
        // Bound the preview DOM even for machine-generated title sources.
        const start = Math.max(0, Math.min(entries.length-128, entries.indexOf(parts[current])-64));
        if (start) preview.append("…");
        for (const part of entries.slice(start,start+128)) {
            let node = document.createElement("span");
            node.textContent = snippet(part.text || "〔保留内容〕",256);
            if (!part.editable) node.className = "title-protected";
            if (part === parts[current]) node.classList.add("title-current");
            for (const style of new Set(part.styles)) {
                if (!supported.has(style)) continue;
                const wrapper = document.createElement(style);
                wrapper.append(node);
                node = wrapper;
            }
            preview.append(node);
        }
        if (entries.length > start+128) preview.append("…");
        if (!entries.length) preview.textContent = "无标题";
        const dirty = changes().length;
        $("titleSummary").textContent = dirty ? dirty+" 处修改待保存" : "引用、公式和图片等内容保留原样";
        for (const btn of $("titleFormats").children) {
            btn.disabled = !parts[current].editable;
            btn.setAttribute("aria-pressed",String(parts[current].styles.includes(btn.dataset.style)));
        }
    }

    function describe(button,part) {
        const text = part.text ? snippet(part.text,64) :
            !part.editable ? "保留内容" : part.original?.text ? "保存后移除" : "空片段";
        button.textContent = (part.editable ? "" : "只读 · ") + text;
        button.classList.toggle("modified",Boolean(edit(part)));
    }

    function select(position) {
        current = position;
        const first = Math.floor(position/pageSize)*pageSize;
        const last = Math.min(first+pageSize, parts.length);
        $("titlePage").textContent = (first+1)+"–"+last+" / "+parts.length;
        $("titlePrev").disabled = first === 0;
        $("titleNext").disabled = last === parts.length;
        list.replaceChildren();
        for (let i = first; i < last; i++) {
            const part = parts[i];
            const button = document.createElement("button");
            button.className = "title-part";
            if (part.original) button.dataset.index = part.original.index;
            button.setAttribute("aria-current",String(i === current));
            describe(button,part);
            button.onclick = () => select(i);
            list.append(button);
        }
        const part = parts[current];
        $("titlePartLabel").textContent = "片段 "+(current+1)+(part.editable ? "" : " · 只读");
        area.readOnly = !part.editable;
        area.value = part.text;
        area.placeholder = part.editable ? "输入标题文字" : "此片段仅保留原始结构";
        $("titlePartHint").textContent = part.editable
            ? "格式应用于整个片段。仅支持单行文字，清空后保存即可移除。"
            : "特殊片段无法在此修改。可以选中其他文字或在末尾追加。";
        paint();
        if (panel.open) focusPart();
    }

    function focusPart() {
        list.querySelector('[aria-current="true"]').scrollIntoView({block:"nearest"});
        area.focus({preventScroll:true});
    }

    function toggle(style) {
        const part = parts[current];
        if (!part.editable || saved || pending) return;
        if (part.styles.includes(style)) part.styles = part.styles.filter(s => s !== style);
        else part.styles.push(style);
        changed();
        area.focus();
    }

    function changed() {
        $("titleDecision").hidden = true;
        $("titleError").textContent = "";
        $("titleDraft").hidden = true;
        describe(list.querySelector('[aria-current="true"]'),parts[current]);
        paint();
    }
    area.oninput = () => {
        if (area.readOnly || saved || pending) return;
        parts[current].text = area.value;
        changed();
    };
    for (const [style,title] of formats) {
        const button = document.createElement("button");
        button.dataset.style = style;
        button.textContent = title;
        button.onclick = () => toggle(style);
        $("titleFormats").append(button);
    }
    $("titlePrev").onclick = () => select(Math.max(0,current-pageSize));
    $("titleNext").onclick = () => select(Math.min(parts.length-1,current+pageSize));
    $("titleAdd").onclick = () => {
        if (parts.at(-1)?.original || parts.at(-1)?.text) parts.push(newPart());
        select(parts.length-1);
    };

    save.onclick = async () => {
        if (pending) return;
        pending = panel.inert = true;
        panel.setAttribute("aria-busy","true");
        $("titleDecision").hidden = true;
        $("titleError").textContent = "";
        try {
            const edits = changes();
            if (!saved && edits.length) {
                const encoder = new TextEncoder();
                if (edits.some(e => /[\r\n\0]/.test(e.text) || encoder.encode(e.text).length > 4096)) {
                    throw Error("每个修改的片段只能包含单行文字，最多 4096 字节");
                }
                await api("edit_title",{...key,edits});
                saved = true;
            }
            if (saved) await afterSave(key.id);
            panel.close();
        } catch (e) {
            if (saved) {
                $("titleWorkspace").inert = true;
                $("titleDraft").hidden = true;
                $("titleSummary").textContent = "标题已保存";
                save.textContent = "重新加载";
                $("titleError").textContent = "刷新失败，请重新加载。"+String(e);
            } else {
                // Never advance the revision or overwrite another window's edit.
                $("titleError").textContent = String(e)+"。草稿仍在，可复制下方文字后关闭。";
                $("titleDraft").value = parts.map(part => part.text).join("");
                $("titleDraft").hidden = false;
            }
        } finally {
            panel.setAttribute("aria-busy","false");
            pending = panel.inert = false;
        }
    };
    $("titleCancel").onclick = () => {
        if (pending) return;
        if (saved || !changes().length) return panel.close();
        $("titleDecision").hidden = false;
        $("titleContinue").focus();
    };
    $("titleContinue").onclick = () => {
        $("titleDecision").hidden = true;
        area.focus();
    };
    $("titleDiscard").onclick = () => { if (!pending) panel.close(); };
    panel.oncancel = event => {
        event.preventDefault();
        if (!$("titleDecision").hidden) $("titleContinue").click();
        else $("titleCancel").click();
    };
    panel.onkeydown = event => {
        if (event.isComposing || (!event.ctrlKey && !event.metaKey)) return;
        const command = event.key.toLowerCase();
        const style = {b:"strong",i:"em",u:"u"}[command];
        if (command === "s" || (style && event.target === area)) {
            event.preventDefault();
            event.stopPropagation();
            if (command === "s") save.click();
            else toggle(style);
        }
    };

    return async identity => {
        if (panel.open || pending) return;
        pending = true;
        key = {...identity};
        try {
            const rows = await api("title_parts",key);
            parts = rows.map(existing);
        } finally {
            pending = false;
        }
        if (!parts.length) parts.push(newPart());
        saved = false;
        save.textContent = "保存标题";
        $("titleWorkspace").inert = false;
        $("titleDecision").hidden = $("titleDraft").hidden = true;
        $("titleError").textContent = $("titleDraft").value = "";
        select(Math.max(0,parts.findIndex(part => part.editable)));
        panel.showModal();
        focusPart();
    };
}
