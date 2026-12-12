// Resolve internal links against the already scoped asset list only. The
// original URI never becomes href/src and cannot load a remote PDF.
export function pdfLink(node, assets, open) {
    const data = type => node.Children?.find(c => c.Type === type)?.Data;
    const raw = node.TextMarkFileAnnotationRefID ?? node.TextMarkAHref ??
        data("NodeFileAnnotationRefID") ?? data("NodeLinkDest");
    if (typeof raw !== "string" || !raw.startsWith("assets/")) return;
    const [path, query] = raw.split("#",1)[0].split("?",2);
    const match = /^(assets\/.+\.[pP][dD][fF])(?:\/(\d{14}-[a-z0-9]{7}))?$/.exec(path);
    if (!match) return;
    let file = assets.get(match[1]);
    if (!file) {
        try { file = assets.get(decodeURIComponent(match[1])); }
        catch { return; }
    }
    if (!file) return;
    const params = new URLSearchParams(query);
    if (params.getAll("box").some(value => value && value!==file.pdf_box)) return;
    const page = Number(params.get("page"));
    const target = {focus:match[2] || null, page:Number.isInteger(page) && page > 0 && page <= 100000 ? page : 1};
    const button = document.createElement("button");
    button.type = "button";
    button.className = "attachment pdf-link";
    if (target.focus) button.dataset.annotation = target.focus;
    button.textContent = (target.focus ? "↗ " : "PDF · ") +
        (node.TextMarkTextContent || data("NodeFileAnnotationRefText") || data("NodeLinkText") || file.path);
    button.title = target.focus ? "定位 PDF 批注" : "阅读或下载 PDF";
    button.onclick = () => open(file,target);
    return button;
}

const colors = ["#d23f31","#f5822e","#faca5a","#7cc868","#fc5c88","#69b0f2","#c885da"];
function position(el,[l,t,r,b]) {
    el.style.left = l*100+"%";
    el.style.top = t*100+"%";
    el.style.width = (r-l)*100+"%";
    el.style.height = (b-t)*100+"%";
    return el;
}

// The transparent, selectable layer follows the normalized PDF word boxes.
// Selection snaps to whole words; rotation changes the physical reading axis.
function textLayer(layer,{words,rotation}) {
    const context = document.createElement("canvas").getContext("2d");
    context.font = "100px sans-serif";
    const vertical = rotation === 90 || rotation === 270;
    const fragment = document.createDocumentFragment();
    for (const word of words) {
        const outer = position(document.createElement("span"),word.rect);
        outer.className = "pdf-word";
        const text = document.createElement("span");
        text.textContent = word.text;
        const advance = Math.max(1,context.measureText(word.text).width);
        const [l,t,r,b] = word.rect;
        // Percent font dimensions are computed in resize(), including zoom.
        outer.adjust = (width,height) => {
            const x = width*(r-l), y = height*(b-t);
            const sx = (vertical ? y : x)/advance, sy = (vertical ? x : y)/100;
            text.style.transform = "translate(-50%,-50%) rotate("+rotation+"deg) scale("+sx+","+sy+")";
        };
        outer.append(text);
        fragment.append(outer);
    }
    layer.replaceChildren(fragment);
}

function selectedWords(layer,words) {
    const selection = window.getSelection();
    if (!selection?.rangeCount || selection.isCollapsed) return;
    const range = selection.getRangeAt(0);
    if (!layer.contains(range.commonAncestorContainer)) return;
    const parts = [];
    for (let i=0; i<words.length; ++i) {
        if (range.intersectsNode(layer.children[i].firstChild.firstChild)) parts.push(words[i]);
    }
    if (!parts.length) return;
    if (parts.length > 512) throw Error("每次最多高亮 512 个词，请缩小选区。");
    return {area:false,rects:parts.map(w=>w.rect),text:parts.map(w=>w.text).join(" ")};
}

function pdfURL(png) {
    const data = atob(png);
    const bytes = new Uint8Array(data.length);
    for (let i=0; i<data.length; ++i) bytes[i] = data.charCodeAt(i);
    return URL.createObjectURL(new Blob([bytes],{type:"image/png"}));
}

export function openPDF(api, identity, file, target, onCitation) {
    if (document.getElementById("pdfDialog")) return;
    const dialog = document.createElement("dialog");
    dialog.id = "pdfDialog";
    dialog.setAttribute("aria-labelledby","pdfName");
    // Static shell. All attachment metadata and annotation content are text.
    dialog.innerHTML = `
    <div id="pdfBar">
      <strong id="pdfName"></strong>
      <div><button id="pdfPrev" aria-label="上一页">‹</button>
      <input id="pdfPage" aria-label="页码" type="number" min="1">
      <span id="pdfCount"></span><button id="pdfNext" aria-label="下一页">›</button></div>
      <div><button id="pdfMinus" aria-label="缩小">−</button>
      <button id="pdfZoom" title="适合宽度">100%</button><button id="pdfPlus" aria-label="放大">＋</button></div>
      <button id="pdfDownload">下载原件</button><button id="pdfClose">关闭</button>
    </div>
    <div id="pdfBody">
      <div id="pdfScroll" tabindex="0" aria-label="PDF 页面">
        <div id="pdfSheet">
          <img id="pdfImage" alt="" draggable="false">
          <div id="pdfMarks"></div><div id="pdfWords"></div>
        </div>
      </div>
      <div id="pdfTools">
        <div id="pdfActions"><button id="pdfCapture">高亮选词</button>
          <button id="pdfArea" aria-pressed="false">框选区域</button>
          <select id="pdfColor" aria-label="批注颜色">
            <option value="1">红色</option><option value="2">橙色</option>
            <option value="3" selected>黄色</option><option value="4">绿色</option>
            <option value="5">粉色</option><option value="6">蓝色</option><option value="7">紫色</option>
          </select>
        </div>
        <div id="pdfHint"></div>
        <div id="pdfEdit" hidden>
          <label id="pdfLabel" for="pdfExcerpt">摘录</label>
          <textarea id="pdfExcerpt" rows="2" maxlength="8192"></textarea>
          <label for="pdfNote">备注 · 随批注引用追加到文末</label>
          <textarea id="pdfNote" rows="2" placeholder="选填" maxlength="16384"></textarea>
          <div><button id="pdfSave">保存批注</button><button id="pdfCite">引用到文末</button></div>
          <div><button id="pdfDiscard">取消编辑</button><button id="pdfRemove">删除批注</button></div>
        </div>
        <div id="pdfDecision" hidden>
          <span id="pdfQuestion"></span>
          <button id="pdfBack">返回</button><button id="pdfConfirm">确认</button>
        </div>
        <input id="pdfSearch" type="search" placeholder="搜索批注" aria-label="搜索批注">
        <div id="pdfList"></div>
      </div>
    </div>
    <div id="pdfError" role="status"></div>`;
    document.body.append(dialog);
    const $ = id => dialog.querySelector("#pdf"+id);
    const key = {...identity,asset:file.id};
    const sheet = $("Sheet"), layer = $("Words"), scroll = $("Scroll");
    let current, url, busy = false, zoom = 100, draft, active, drag, cached;
    let confirmed;
    const message = text => { $("Error").textContent = String(text); };
    const dirty = () => !!draft || $("Note").value !== "";
    function blocked() {
        if (busy || confirmed) return true;
        if (dirty()) {
            message("请先保存或取消当前批注编辑。");
            return true;
        }
        return false;
    }
    function pending(value) {
        busy = value;
        dialog.setAttribute("aria-busy",String(value));
        $("Body").inert = $("Bar").inert = value;
    }
    function ask(label,callback) {
        confirmed = callback;
        $("Question").textContent = label;
        $("Decision").hidden = !callback;
        $("Edit").inert = !!callback;
        if (callback) $("Back").focus();
    }
    $("Back").onclick = () => ask("",null);
    $("Confirm").onclick = () => {
        const callback = confirmed;
        ask("",null);
        callback?.();
    };
    function close() {
        if (busy) return;
        if (confirmed) return ask("",null);
        if (dirty()) return ask("放弃未保存的批注和备注并关闭？",()=>dialog.close());
        dialog.close();
    }
    dialog.oncancel = e => {e.preventDefault();close();};
    $("Close").onclick = close;
    dialog.onclose = () => {
        resize.disconnect();
        if (url) URL.revokeObjectURL(url);
        dialog.remove();
    };
    $("Name").textContent = $("Name").title = file.path;
    $("Download").onclick = async () => {
        pending(true);
        try { message("已保存到 "+await api("download",{id:file.id})); }
        catch (error) { message(error); }
        finally { pending(false); }
    };
    function setZoom(value) {
        zoom = Math.max(50,Math.min(300,value));
        sheet.style.width = zoom+"%";
        $("Zoom").textContent = zoom+"%";
        $("Minus").disabled = zoom===50;
        $("Plus").disabled = zoom===300;
    }
    $("Minus").onclick = () => setZoom(zoom-25);
    $("Plus").onclick = () => setZoom(zoom+25);
    $("Zoom").onclick = () => setZoom(100);
    const resize = new ResizeObserver(() => {
        const {width,height} = sheet.getBoundingClientRect();
        for (const word of layer.children) word.adjust(width,height);
    });
    resize.observe(sheet);
    function draw(preview) {
        const fragment = document.createDocumentFragment();
        const render = (rects,color,border,selected) => {
            for (const rect of rects) {
                const item = position(document.createElement("span"),rect);
                item.className = "pdf-mark"+(border?" border":"")+(selected?" current":"");
                item.style.setProperty("--highlight",colors[color-1]);
                fragment.append(item);
            }
        };
        for (const entry of current.annotations) render(entry.rects,entry.color,entry.border,entry===active);
        if (draft || preview) render(preview?[preview]:draft.rects,Number($("Color").value),preview||draft.area,true);
        $("Marks").replaceChildren(fragment);
    }
    function mode(area) {
        $("Area").setAttribute("aria-pressed",String(area));
        sheet.classList.toggle("area",area);
        $("Hint").textContent = current.warning || (area ? "在页面上按下并拖动，框选一处区域。"
            : current.image.words.length ? "拖选文字后点击「高亮选词」，可校对摘录。" : "未提取到文字。可使用框选区域。");
    }
    function edit(entry,selection) {
        active = entry;
        draft = selection;
        cached = null;
        drag = null;
        mode(false);
        $("Edit").hidden = !active && !draft;
        $("Excerpt").readOnly = !!active;
        $("Excerpt").value = active?.content ?? draft?.text ?? "";
        $("Label").textContent = draft?.area ? "区域说明" : "摘录";
        $("Note").value = "";
        $("Save").hidden = !draft;
        $("Cite").textContent = draft ? "保存并引用" : "引用到文末";
        $("Remove").hidden = !active;
        $("Discard").textContent = active ? "收起" : "取消编辑";
        $("Capture").disabled = !!current.warning || !current.image.words.length;
        $("Area").disabled = !!current.warning;
        draw();
        for (const row of $("List").querySelectorAll("[data-annotation]")) {
            row.setAttribute("aria-pressed",String(row.dataset.annotation===entry?.id));
        }
        if (entry) {
            const marker = $("Marks").querySelector(".current");
            if (marker) marker.scrollIntoView({block:"center",inline:"center"});
            else message("本页批注位置不在可见范围内。");
        }
    }
    function list() {
        const keyword = $("Search").value.trim().toLowerCase();
        const rows = current.annotations.filter(a => !keyword || a.content.toLowerCase().includes(keyword));
        const holder = $("List");
        holder.replaceChildren();
        if (!rows.length) holder.textContent = keyword?"没有匹配项":"暂无批注";
        let index = 0;
        function more() {
            const end = Math.min(index+75,rows.length);
            for (;index<end;index++) {
                const item = rows[index];
                const button = document.createElement("button");
                button.dataset.annotation = item.id;
                button.setAttribute("aria-pressed",String(active===item));
                button.style.borderLeftColor = colors[item.color-1];
                button.textContent = "第 "+item.pages.join("、")+" 页 · "+(item.content || "区域批注").slice(0,120);
                button.onclick = () => {
                    if (blocked()) return;
                    message("");
                    if (item.pages.includes(current.page)) edit(item);
                    else load(item.pages[0],item.id);
                };
                holder.append(button);
            }
            if (index < rows.length) {
                const button = document.createElement("button");
                button.textContent = "更多批注";
                button.onclick = () => {button.remove();more();};
                holder.append(button);
            }
        }
        more();
    }
    $("Search").oninput = () => {if (current) list();};
    async function load(page,focus,saved=false) {
        if (busy || (current && blocked())) return;
        pending(true);
        message("正在本机读取第 "+page+" 页…");
        try {
            const data = await api("pdf_page",{...key,page,focus});
            const next = pdfURL(data.image.png);
            delete data.image.png;
            const img = new Image();
            img.src = next;
            try { await img.decode(); }
            catch { URL.revokeObjectURL(next); throw Error("PDF 页面渲染失败。"); }
            if (url) URL.revokeObjectURL(url);
            url = next;
            current = data;
            $("Image").src = next;
            sheet.style.aspectRatio = img.naturalWidth+" / "+img.naturalHeight;
            $("Count").textContent = "/ "+data.count;
            $("Page").value = data.page;
            $("Page").max = data.count;
            $("Prev").disabled = data.page===1;
            $("Next").disabled = data.page===data.count;
            textLayer(layer,data.image);
            // A page with the same size as the last one needs no resize event.
            const {width,height} = sheet.getBoundingClientRect();
            for (const word of layer.children) word.adjust(width,height);
            scroll.scrollTop = scroll.scrollLeft = 0;
            const entry = data.annotations.find(item=>item.id===focus);
            message(data.warning || (focus && !entry ? "未找到这条批注。" : saved ? "已保存到本机" : ""));
            edit(entry);
            list();
        } catch (error) {
            if (current) $("Page").value = current.page;
            message((saved?"已保存，刷新失败，请重新打开。":"")+String(error));
        } finally {pending(false);}
    }
    function goto(page) {
        if (current) $("Page").value = current.page;
        if (blocked()) return;
        if (!Number.isInteger(page) || page<1 || page>(current?.count||100000)) return message("请输入有效页码。");
        load(page);
    }
    dialog.onkeydown = e => {
        if (busy || !current || confirmed || e.target.matches("input,textarea,select")) return;
        if (e.key!=="PageUp" && e.key!=="PageDown") return;
        e.preventDefault();
        const next = current.page + (e.key==="PageUp" ? -1 : 1);
        if (next>=1 && next<=current.count) goto(next);
    };
    $("Page").onkeydown = e => {if (e.key==="Enter") goto(Number(e.target.value));};
    $("Page").onchange = e => goto(Number(e.target.value));
    $("Next").onclick = () => {if (current) goto(current.page+1);};
    $("Prev").onclick = () => {if (current) goto(current.page-1);};
    $("Color").onchange = () => {if (current) draw();};
    $("Discard").onclick = () => {
        if (dirty()) ask("放弃未保存的批注和备注？",()=>{edit();message("");});
        else edit();
    };
    $("Area").onclick = () => {
        if (current && !blocked()) {
            message("");
            mode(!sheet.classList.contains("area"));
        }
    };
    const point = event => {
        const bounds = sheet.getBoundingClientRect();
        const clamp = n => Math.max(0,Math.min(n,1));
        return [clamp((event.clientX-bounds.left)/bounds.width),clamp((event.clientY-bounds.top)/bounds.height)];
    };
    function rectangle(event) {
        const [x,y] = point(event);
        const [a,b] = drag.origin;
        return [Math.min(a,x),Math.min(b,y),Math.max(a,x),Math.max(b,y)];
    }
    sheet.onpointerdown = e => {
        if (!sheet.classList.contains("area") || e.button!==0 || blocked()) return;
        e.preventDefault();
        sheet.setPointerCapture(e.pointerId);
        drag = {origin:point(e),id:e.pointerId};
    };
    sheet.onpointermove = e => {if (drag?.id===e.pointerId) draw(rectangle(e));};
    sheet.onpointercancel = () => {drag=null;if (current) draw();};
    sheet.onpointerup = e => {
        if (drag?.id!==e.pointerId) return;
        const rect = rectangle(e);
        drag = null;
        if (rect[2]-rect[0]<0.003 || rect[3]-rect[1]<0.003) return draw();
        edit(null,{rects:[rect],area:true,text:"第 "+current.page+" 页区域"});
        $("Excerpt").select();
    };
    layer.onpointerup = () => {
        cached = null;
        try { cached = selectedWords(layer,current.image.words); }
        catch (error) {message(error);}
    };
    $("Capture").onmousedown = e => e.preventDefault();
    $("Capture").onclick = () => {
        if (!current || blocked()) return;
        try {
            const data = selectedWords(layer,current.image.words) || cached;
            if (!data) return message("请先在本页拖选文字。");
            window.getSelection()?.removeAllRanges();
            edit(null,data);
            message("");
        } catch (error) {message(error);}
    };
    async function save(kind) {
        if (busy || !current || current.warning || confirmed || (!draft && !active)) return;
        const note = $("Note").value;
        const action = kind==="remove" ? {kind,annotation:active.id}
            : draft ? {...draft,kind:"add",text:$("Excerpt").value,color:Number($("Color").value),
                page:current.page,note:kind==="cite" || note.trim() ? note : null}
            : {kind:"cite",annotation:active.id,note};
        pending(true);
        message("正在保存…");
        let result;
        try {
            result = await api("pdf_save",{...key,version:current.version,edit:action});
        } catch (error) {
            message(error);
            return;
        } finally {pending(false);}
        // A committed citation is never retried if the following refresh fails.
        if (result.revision!=null) {
            dialog.close();
            onCitation();
        } else {
            edit();
            await load(current.page,kind==="remove"?null:result.annotation,true);
        }
    }
    $("Note").oninput = () => { $("Save").hidden = !draft || !!$("Note").value.trim(); };
    $("Save").onclick = () => save("add");
    $("Cite").onclick = () => save("cite");
    $("Remove").onclick = () => {
        if (!blocked()) ask("删除这条批注？文档中的现有引用将无法定位。",()=>save("remove"));
    };
    for (const name of ["Capture","Area","Prev","Next"]) $(name).disabled = true;
    dialog.showModal();
    load(target.page,target.focus);
}
