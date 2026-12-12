const maxBytes = 256 * 1024;
const encoder = new TextEncoder();
const languages = new Map([
    ["chi_sim","简体中文"], ["eng","英语"], ["chi_tra","繁体中文"],
    ["jpn","日语"], ["kor","韩语"], ["fra","法语"], ["deu","德语"],
    ["spa","西班牙语"], ["rus","俄语"], ["por","葡萄牙语"]
]);

export function ocrDialog(api,afterSave) {
    const panel = document.createElement("dialog");
    panel.id = "ocrDialog";
    panel.setAttribute("aria-labelledby","ocrHeading");
    // Only the static shell is HTML. File names, languages and all recognized
    // text are assigned as text or form values.
    panel.innerHTML = `
        <div class="row"><h3 id="ocrHeading">图片识字</h3><button id="ocrCancel">关闭</button></div>
        <p id="ocrPath"></p>
        <div id="ocrWorkspace">
            <div id="ocrImage" hidden></div>
            <div>
                <fieldset id="ocrOptions">
                    <legend>本地识别语言 · 最多选 3 种</legend>
                    <div id="ocrLanguages"></div>
                </fieldset>
                <div class="row">
                    <span id="ocrPrivacy">本机识别，不上传图片。支持最多 2,000,000 字节的 PNG / JPEG，超时 7 秒。</span>
                    <button id="ocrRecognize">开始识别</button>
                </div>
                <div class="row">
                    <label for="ocrText">图片文字</label>
                    <span id="ocrSize"></span>
                </div>
                <textarea id="ocrText" rows="6" spellcheck="false" placeholder="可直接输入、粘贴或校对识别结果"></textarea>
                <div id="ocrReview" hidden>
                    <label for="ocrCandidate">新识别结果</label>
                    <textarea id="ocrCandidate" rows="4" readonly></textarea>
                    <div class="row">
                        <button id="ocrIgnore">放弃结果</button>
                        <button id="ocrAppend">追加到末尾</button>
                        <button id="ocrUse">替换草稿</button>
                    </div>
                </div>
            </div>
        </div>
        <p id="ocrError" role="alert"></p>
        <div id="ocrDecision" class="row" hidden>
            <span>放弃未保存的图片文字？</span>
            <button id="ocrContinue">继续校对</button><button id="ocrDiscard">放弃修改</button>
        </div>
        <div class="row" id="ocrActions">
            <span id="ocrStatus" role="status"></span>
            <button id="ocrSelect">全选文字</button>
            <button id="ocrSave" title="Ctrl / ⌘ + S">保存文字</button>
        </div>`;
    document.body.append(panel);
    const $ = id => panel.querySelector("#"+id);
    const area = $("ocrText"), candidate = $("ocrCandidate");
    const error = $("ocrError"), status = $("ocrStatus");
    const save = $("ocrSave"), run = $("ocrRecognize");
    let key, original, version, pending = false, saved = false, generation = 0;
    let choices = [];

    function update() {
        const bytes = encoder.encode(area.value).length;
        const large = bytes > maxBytes;
        const changed = area.value !== original;
        $("ocrSize").textContent = (bytes/1024).toLocaleString("zh-CN",{maximumFractionDigits:2})+" / 256 KiB";
        $("ocrSize").classList.toggle("ocr-over",large);
        area.readOnly = pending || saved;
        $("ocrOptions").disabled = pending || saved;
        const selected = choices.filter(box => box.checked).length;
        for (const box of choices) box.disabled = !box.checked && selected >= 3;
        const reviewing = !$("ocrReview").hidden;
        run.disabled = pending || saved || reviewing || !selected || selected > 3;
        save.disabled = pending || (!saved && (large || !changed || reviewing));
        $("ocrCancel").disabled = $("ocrSelect").disabled = pending;
        $("ocrReview").inert = pending || saved;
        panel.setAttribute("aria-busy",String(pending));
        if (pending || saved) return;
        if (large) status.textContent = "超出 256 KiB，请缩短文字后保存。";
        else if (changed) status.textContent = area.value ? "草稿尚未保存" : "保存后会清空图片文字";
        else status.textContent = original ? "已加载本地缓存" : "可本地识别或手动录入";
    }
    function hideReview() {
        candidate.value = "";
        $("ocrReview").hidden = true;
    }
    function edited() {
        $("ocrDecision").hidden = true;
        error.textContent = "";
        update();
    }
    function replaceDraft(text) {
        area.value = text;
        hideReview();
        edited();
        area.focus();
    }
    function showPreview(assetId) {
        const slot = $("ocrImage");
        slot.replaceChildren();
        slot.hidden = true;
        const source = Array.from(document.querySelectorAll("#reader img[data-asset-id]"))
            .find(image => image.dataset.assetId === String(assetId) && image.src.startsWith("blob:"));
        if (!source) return;
        const image = document.createElement("img");
        image.alt = "识别原图";
        image.onerror = () => { if (slot.contains(image)) slot.hidden = true; };
        image.src = source.src;
        slot.append(image);
        slot.hidden = false;
    }
    async function loadLanguages(session) {
        const host = $("ocrLanguages");
        host.textContent = "正在检查本地语言包…";
        let codes, reason;
        try {
            codes = [...new Set(await api("ocr_languages"))].filter(code => code !== "osd");
        } catch (e) {
            codes = [];
            reason = String(e);
        }
        if (!panel.open || session !== generation) return;
        host.replaceChildren();
        if (!codes.length) {
            host.textContent = (reason || "未检测到可用的 Tesseract 或语言包")+"。仍可手动录入。";
        } else {
            const priority = code => code === "chi_sim" ? 0 : code === "eng" ? 1 : 2;
            codes.sort((a,b) => priority(a)-priority(b));
            choices = codes.map((code,i) => {
                const label = document.createElement("label");
                const box = document.createElement("input");
                box.type = "checkbox";
                box.value = code;
                box.checked = i === 0;
                box.onchange = update;
                label.append(box,languages.get(code) || code);
                label.title = code;
                host.append(label);
                return box;
            });
        }
        update();
    }
    run.onclick = async () => {
        if (pending || saved || run.disabled) return;
        const language = choices.filter(box => box.checked).map(box => box.value).join("+");
        if (!language) return;
        pending = true;
        update();
        $("ocrDecision").hidden = true;
        error.textContent = "";
        status.textContent = "正在本机识别…";
        let result;
        try {
            result = await api("ocr_recognize",{...key,language});
        } catch (e) {
            error.textContent = String(e)+"。仍可手动录入。";
        } finally {
            pending = false;
            update();
        }
        if (result === undefined) return;
        if (!result.trim()) {
            status.textContent = "未识别到文字，可尝试更换语言。";
        } else if (result === area.value) {
            hideReview();
            status.textContent = "识别结果与现有文字一致";
        } else if (area.value || area.value !== original) {
            candidate.value = result;
            $("ocrReview").hidden = false;
            update();
            status.textContent = "请校对新结果，草稿未更改。";
            candidate.focus();
        } else {
            replaceDraft(result);
        }
    };
    area.oninput = edited;
    $("ocrUse").onclick = () => replaceDraft(candidate.value);
    $("ocrAppend").onclick = () => replaceDraft(area.value + (area.value && !area.value.endsWith("\n") ? "\n" : "") + candidate.value);
    $("ocrIgnore").onclick = () => { hideReview(); update(); };
    $("ocrSelect").onclick = () => { area.focus(); area.select(); };
    save.onclick = async () => {
        if (pending || save.disabled) return;
        pending = true;
        update();
        $("ocrDecision").hidden = true;
        error.textContent = "";
        status.textContent = saved ? "正在刷新…" : "正在保存…";
        try {
            if (!saved) {
                await api("ocr_save",{...key, version, text:area.value});
                saved = true;
            }
            await afterSave(key.id);
            panel.close();
        } catch (e) {
            if (saved) {
                status.textContent = "文字已保存，刷新失败";
                save.textContent = "重新加载";
                error.textContent = String(e);
            } else {
                error.textContent = String(e)+"。草稿已保留，可全选后复制。";
            }
        } finally {
            pending = false;
            update();
        }
    };
    $("ocrCancel").onclick = () => {
        if (pending) return;
        if (saved || area.value === original) return panel.close();
        $("ocrDecision").hidden = false;
        $("ocrContinue").focus();
    };
    $("ocrContinue").onclick = () => { $("ocrDecision").hidden = true; area.focus(); };
    $("ocrDiscard").onclick = () => { if (!pending) panel.close(); };
    panel.onclose = () => {
        if (panel.open) return;
        $("ocrImage").replaceChildren();
        area.value = original = candidate.value = "";
    };
    panel.oncancel = event => {
        event.preventDefault();
        if (!$("ocrDecision").hidden) $("ocrContinue").click();
        else $("ocrCancel").click();
    };
    panel.onkeydown = event => {
        if (!event.isComposing && (event.ctrlKey || event.metaKey) && event.key.toLowerCase() === "s") {
            event.preventDefault();
            event.stopPropagation();
            save.click();
        }
    };
    return async (id,asset) => {
        if (panel.open || pending) return;
        pending = true;
        key = {id,asset};
        let cache;
        try {
            cache = await api("ocr_get",key);
        } finally {
            pending = false;
        }
        saved = false;
        choices = [];
        version = cache.version;
        $("ocrPath").textContent = cache.path + (cache.portable ? "" : " · 此图片没有独立的原版缓存键，校对内容仅保存在本地数据库");
        area.value = cache.text;
        original = area.value;
        save.textContent = "保存文字";
        hideReview();
        showPreview(asset);
        edited();
        panel.showModal();
        area.focus();
        await loadLanguages(++generation);
    };
}
