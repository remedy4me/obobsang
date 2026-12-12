import {capture, regions, lines, patch, removalMessage} from "./pdf-selection.js";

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
      <button id="pdfPair" aria-pressed="false" title="同时显示下一页，可跨页拖选">双页</button>
      <button id="pdfDownload">下载原件</button><button id="pdfClose">关闭</button>
    </div>
    <div id="pdfBody">
      <div id="pdfScroll" tabindex="0" aria-label="PDF 页面">
        <div id="pdfPages"></div>
      </div>
      <div id="pdfTools">
        <div id="pdfActions"><button id="pdfCapture">高亮选词</button>
          <button id="pdfArea" aria-pressed="false">框选区域</button>
          <select id="pdfColor" aria-label="批注颜色">
            <option value="1">红色</option><option value="2">橙色</option>
            <option value="3" selected>黄色</option><option value="4">绿色</option>
            <option value="5">粉色</option><option value="6">蓝色</option><option value="7">紫色</option>
          </select>
          <select id="pdfStyle" aria-label="批注样式">
            <option value="text">高亮</option><option value="border">边框</option>
          </select>
        </div>
        <div id="pdfHint"></div>
        <div id="pdfEdit" hidden>
          <div id="pdfLocations"></div>
          <div id="pdfDetails"></div>
          <button id="pdfRedraw" aria-pressed="false">重画当前页区域</button>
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
    const pages = $("Pages"), scroll = $("Scroll");
    let current, frames = [], busy = false, zoom = 100, draft, active, drag, cached;
    let confirmed, pair = false, baseline = "", region, redraw = false;
    const border = () => $("Style").value==="border";
    const changes = () => patch(active,baseline,$("Excerpt").value,Number($("Color").value),border(),region);
    const message = text => { $("Error").textContent = String(text); };
    const dirty = () => !!draft || !!changes() || $("Note").value !== "";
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
        for (const id of ["Edit","Actions","Pages","List","Search"]) $(id).inert = !!callback;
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
        for (const frame of frames) URL.revokeObjectURL(frame.url);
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
        pages.style.width = zoom+"%";
        $("Zoom").textContent = zoom+"%";
        $("Minus").disabled = zoom===50;
        $("Plus").disabled = zoom===300;
    }
    $("Minus").onclick = () => setZoom(zoom-25);
    $("Plus").onclick = () => setZoom(zoom+25);
    $("Zoom").onclick = () => setZoom(100);
    function adjust(frame) {
        const {width,height} = frame.sheet.getBoundingClientRect();
        for (const word of frame.layer.children) word.adjust(width,height);
    }
    const resize = new ResizeObserver(() => frames.forEach(adjust));
    function draw(preview) {
        for (const {data,marks,width,height} of frames) {
            const fragment = document.createDocumentFragment();
            const render = (rects,color,edge,selected,area,id) => {
                const boxes = area ? rects : lines(rects,data.image.rotation,width,height);
                for (const rect of boxes) {
                    const item = position(document.createElement("span"),rect);
                    item.className = "pdf-mark"+(edge?" border":"")+(selected?" current":"");
                    if (id) item.dataset.mark=id;
                    item.style.setProperty("--highlight",colors[color-1]);
                    fragment.append(item);
                }
            };
            for (const entry of data.annotations) {
                const selected = entry.id===active?.id;
                const rects = selected && region?.page===data.page ? region.rects : entry.rects;
                render(rects,selected?Number($("Color").value):entry.color,
                    selected?border():entry.border,selected,entry.area,entry.id);
            }
            const piece = (preview || draft?.pages)?.find(p=>p.page===data.page);
            if (piece) render(piece.rects,Number($("Color").value),border(),true,!!preview || draft.area);
            marks.replaceChildren(fragment);
        }
    }
    function mode(area,replace=false) {
        redraw=replace;
        $("Area").setAttribute("aria-pressed",String(area && !replace));
        $("Redraw").setAttribute("aria-pressed",String(replace));
        pages.classList.toggle("area",area);
        $("Hint").textContent = current.warning || (replace ? "在已有区域所在页拖出新矩形，保存后替换该页区域。"
            : area ? "按下并拖动，框选一处区域。双页时可以跨页。"
            : frames.some(f=>f.data.image.words.length) ? "拖选文字后点击「高亮选词」。双页时可跨页拖选。"
            : "未提取到文字。可使用框选区域。");
    }
    function controls() {
        const changed = !!changes();
        $("Save").hidden = (!draft && !changed) || !!$("Note").value.trim();
        $("Save").textContent = active ? "保存修改" : "保存批注";
        $("Cite").textContent = draft || changed ? "保存并引用" : "引用到文末";
        $("Discard").textContent = dirty() ? "取消编辑" : "收起";
        $("Remove").disabled = dirty();
    }
    function locations(entry) {
        const links=$("Locations");
        links.replaceChildren();
        for (const page of new Set(entry?.pages || draft?.pages.map(p=>p.page) || [])) {
            const item=document.createElement("button");
            item.textContent="第 "+page+" 页";
            item.setAttribute("aria-pressed",String(page===current.page));
            item.dataset.page=String(page);
            item.onclick=()=>{
                const frame=frames.find(f=>f.data.page===page);
                if (frame) {
                    (frame.marks.querySelector(".current") || frame.sheet).scrollIntoView({block:"center",inline:"center"});
                    for (const b of links.children) b.setAttribute("aria-pressed",String(b===item));
                } else if (!blocked()) load(page,null,false,entry?.id);
            };
            links.append(item);
        }
    }
    function edit(entry,selection) {
        active = entry;
        draft = selection;
        cached = null;
        region = null;
        drag = null;
        mode(false);
        $("Edit").hidden = !active && !draft;
        $("Excerpt").readOnly = !!entry && (!entry.editable || entry.fixed_label);
        $("Excerpt").value = active?.content ?? draft?.text ?? "";
        baseline = $("Excerpt").value;
        $("Label").textContent = (draft?.area || active?.area) ? "区域说明" : "摘录";
        $("Note").value = "";
        $("Remove").hidden = !active;
        $("Redraw").hidden = !(entry?.editable && entry.area);
        $("Capture").disabled = !!current.warning || !frames.some(f=>f.data.image.words.length);
        $("Area").disabled = !!current.warning;
        $("Color").disabled = $("Style").disabled = !!entry && !entry.editable;
        if (entry) {
            $("Color").value=String(entry.color);
            $("Style").value=entry.border?"border":"text";
        }
        $("Details").textContent = [
            entry?.related ? "手动关联 "+entry.related+" 个" : "",
            entry && !entry.editable ? "暂不支持修改此批注类型。" :
                entry?.fixed_label ? "图片标识不可修改。" : entry ? "修改不会重写文档中的引用文字。" : ""
        ].filter(Boolean).join(" · ");
        controls();
        locations(entry);
        draw();
        for (const row of $("List").querySelectorAll("[data-annotation]")) {
            row.setAttribute("aria-pressed",String(row.dataset.annotation===entry?.id));
        }
        if (entry) {
            const marker = pages.querySelector(".current");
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
                button.textContent = (item.border?"边框 · ":"高亮 · ")+"第 "+item.pages.join("、")+" 页 · "+(item.content || "区域批注").slice(0,120);
                button.onclick = () => {
                    if (blocked()) return;
                    message("");
                    if (frames.some(f=>item.pages.includes(f.data.page))) edit(item);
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
    async function frameFor(page,focus,second) {
        const data = await api("pdf_page",{...key,page,focus});
        const url = pdfURL(data.image.png);
        delete data.image.png;
        try {
            const image = new Image();
            image.src = url;
            image.alt = "";
            image.draggable = false;
            await image.decode();
            const sheet=document.createElement("div"), marks=document.createElement("div"), layer=document.createElement("div");
            const suffix=second?"Next":"";
            sheet.id="pdfSheet"+suffix;
            marks.id="pdfMarks"+suffix;
            layer.id="pdfWords"+suffix;
            image.id="pdfImage"+suffix;
            sheet.className="pdf-sheet";
            sheet.dataset.page=String(data.page);
            marks.className="pdf-marks";
            layer.className="pdf-words";
            const width=image.naturalWidth, height=image.naturalHeight;
            sheet.style.aspectRatio=width+" / "+height;
            textLayer(layer,data.image);
            sheet.append(image,marks,layer);
            return {data,url,sheet,layer,marks,width,height};
        } catch {
            URL.revokeObjectURL(url);
            throw Error("PDF 页面渲染失败。");
        }
    }
    async function load(page,focus,saved=false,highlight=focus,dual=pair) {
        if (busy || (current && blocked())) return;
        pending(true);
        message("正在本机读取第 "+page+" 页…");
        const next=[];
        try {
            const first=await frameFor(page,focus,false);
            next.push(first);
            const data=first.data;
            if (dual && data.page<data.count) {
                const second=await frameFor(data.page+1,null,true);
                next.push(second);
                if (second.data.version!==data.version) throw Error("批注已变化，请重新读取。");
            }
            resize.disconnect();
            for (const frame of frames) URL.revokeObjectURL(frame.url);
            frames=next;
            pair=dual;
            current = data;
            pages.replaceChildren(...frames.map(f=>f.sheet));
            frames.forEach(frame=>{adjust(frame); resize.observe(frame.sheet);});
            $("Count").textContent = (frames.length>1 ? "–"+(data.page+1)+" " : "")+"/ "+data.count;
            $("Page").value = data.page;
            $("Page").max = data.count;
            $("Pair").disabled = data.count<2;
            $("Pair").setAttribute("aria-pressed",String(pair));
            $("Prev").disabled = data.page===1;
            $("Next").disabled = data.page===data.count;
            scroll.scrollTop = scroll.scrollLeft = 0;
            const entry = data.annotations.find(item=>item.id===highlight);
            message(data.warning || (highlight && !entry ? "未找到这条批注。" : saved ? "已保存到本机" : ""));
            edit(entry);
            list();
        } catch (error) {
            if (frames!==next) for (const frame of next) URL.revokeObjectURL(frame.url);
            if (current) $("Page").value = current.page;
            message((saved?"已保存，刷新失败，请重新打开。":"")+String(error));
        } finally {pending(false);}
    }
    $("Pair").onclick=()=>{
        if (current && !blocked()) load(current.page,null,false,active?.id,!pair);
    };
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
    $("Color").onchange = $("Style").onchange = () => {if (current) {draw();controls();}};
    $("Discard").onclick = () => {
        if (dirty()) ask("放弃未保存的批注和备注？",()=>{edit();message("");});
        else edit();
    };
    $("Area").onclick = () => {
        if (current && !blocked()) {
            const next = !pages.classList.contains("area") || redraw;
            if (active) edit();
            message("");
            $("Style").value=next?"border":"text";
            mode(next);
        }
    };
    $("Redraw").onclick = () => {
        if (!active?.editable || !active.area || busy || confirmed) return;
        mode(!redraw,!redraw);
    };
    const point = event => [event.clientX,event.clientY];
    pages.onpointerdown = e => {
        if (!pages.classList.contains("area") || e.button!==0 || busy || confirmed || drag ||
            !e.target.closest(".pdf-sheet") || (!redraw && blocked())) return;
        e.preventDefault();
        pages.setPointerCapture(e.pointerId);
        drag = {origin:point(e),id:e.pointerId};
    };
    pages.onpointermove = e => {
        if (drag?.id===e.pointerId) draw(regions(frames,drag.origin,point(e)));
    };
    pages.onpointercancel = () => {drag=null;if (current) draw();};
    pages.onpointerup = e => {
        if (!pages.classList.contains("area")) {
            cached=null;
            try { cached=capture(frames,window.getSelection()); }
            catch (error) { message(error); }
            return;
        }
        if (drag?.id!==e.pointerId) return;
        const selected=regions(frames,drag.origin,point(e));
        drag=null;
        if (!selected.length) return draw();
        if (redraw) {
            if (selected.length!==1 || !active.pages.includes(selected[0].page)) {
                message("只能在原有批注所在的单页重画一个矩形。");
                return draw();
            }
            region=selected[0];
            mode(false);
            draw();
            controls();
            return;
        }
        edit(null,{pages:selected,area:true,text:"第 "+selected.map(p=>p.page).join("、")+" 页区域"});
        $("Excerpt").select();
    };
    // Click an existing highlight without blocking drag selection on the text layer.
    pages.onclick = event => {
        if (busy || confirmed || dirty() || pages.classList.contains("area") || cached ||
            !window.getSelection()?.isCollapsed) return;
        const frame=frames.find(f=>f.sheet.contains(event.target));
        if (!frame) return;
        const {left,top,width,height}=frame.sheet.getBoundingClientRect();
        const x=(event.clientX-left)/width,y=(event.clientY-top)/height;
        const match=frame.data.annotations.find(a=>a.rects.some(([l,t,r,b])=>x>=l && x<=r && y>=t && y<=b));
        if (match) edit(current.annotations.find(a=>a.id===match.id));
    };
    $("Capture").onmousedown = e => e.preventDefault();
    $("Capture").onclick = () => {
        if (!current || blocked()) return;
        try {
            const data = capture(frames,window.getSelection()) || cached;
            if (!data) return message("请先在页面中拖选文字。");
            window.getSelection()?.removeAllRanges();
            edit(null,data);
            message("");
        } catch (error) {message(error);}
    };
    async function save(kind,token) {
        if (busy || !current || current.warning || confirmed || (!draft && !active)) return;
        if (kind==="remove" && (dirty() || !active || !token)) return;
        const note = kind==="cite" ? $("Note").value : null;
        const diff=changes();
        if (kind==="save" && (!draft && !diff || $("Note").value.trim())) return;
        const action = kind==="remove" ? {kind:"remove_confirmed",annotation:active.id,token}
            : draft ? {...draft,kind:"mark",text:$("Excerpt").value,color:Number($("Color").value),border:border(),note}
            : diff ? {kind:"update",annotation:active.id,...diff,note}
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
            await load(current.page,null,true,kind==="remove"?null:result.annotation);
        }
    }
    $("Excerpt").oninput=$("Note").oninput=controls;
    $("Save").onclick = () => save("save");
    $("Cite").onclick = () => save("cite");
    $("Remove").onclick = async () => {
        if (!active || blocked()) return;
        pending(true);
        message("正在检查引用…");
        let impact;
        try {
            impact=await api("pdf_impact",{...key,version:current.version,annotation:active.id});
        } catch (error) {
            message(error);
            return;
        } finally { pending(false); }
        message("");
        ask(removalMessage(impact),()=>save("remove",impact.token));
        $("Decision").scrollIntoView({block:"nearest"});
    };
    for (const name of ["Capture","Area","Prev","Next","Pair"]) $(name).disabled = true;
    dialog.showModal();
    load(target.page,target.focus);
}
