import {formulaText} from "./math.js";
// Index adjacent inline text together, but never join distinct paragraphs.
const breaks = new Set(["ARTICLE","DIV","P","H1","H2","H3","H4","H5","H6","LI","PRE",
    "BR","HR","IMG","VIDEO","AUDIO","BLOCKQUOTE","TD","TH","TR"]);

function readerIndex(root) {
    const runs = [], chunks = [];
    let length = 0;
    function boundary() {
        if (length && chunks.at(-1) !== "\n") {
            chunks.push("\n");
            length++;
        }
    }
    function visit(node) {
        if (node.nodeType === Node.TEXT_NODE) {
            if (node.length) {
                runs.push({node, start:length});
                chunks.push(node.data);
                length += node.length;
            }
            return;
        }
        if (node.hidden) return;
        const latex = formulaText(node);
        const block = breaks.has(node.tagName) || (latex !== undefined && node.classList.contains("formula-display"));
        if (block) boundary();
        if (latex !== undefined) {
            if (latex.length) {
                runs.push({node, start:length, formula:true});
                chunks.push(latex);
                length += latex.length;
            }
        } else {
            for (const child of node.childNodes) visit(child);
        }
        if (block) boundary();
    }
    visit(root);
    function locate(offset) {
        let low = 0, high = runs.length;
        while (high-low > 1) {
            const mid = (low+high) >>> 1;
            if (runs[mid].start > offset) high = mid;
            else low = mid;
        }
        return runs[low];
    }
    return {
        text:chunks.join(""),
        range(start,end) {
            const left = locate(start), right = locate(end-1);
            const range = document.createRange();
            // A symbol can span several TeX characters or disappear into
            // layout. Highlight the expression as a unit for source hits.
            if (left.formula && left === right) return left.node;
            if (left.formula) range.setStartBefore(left.node);
            else range.setStart(left.node,start-left.start);
            if (right.formula) range.setEndAfter(right.node);
            else range.setEnd(right.node,end-right.start);
            return range;
        }
    };
}

// Store a checkpoint every 256 results, rather than one DOM Range per hit.
function matches(text, term) {
    const checkpoints = [];
    const literal = term.replace(/[.*+?^${}()|[\]\\]/g,"\\$&");
    const pattern = new RegExp(literal,"giu");
    let match, count = 0;
    while ((match = pattern.exec(text))) {
        if (count%256 === 0) checkpoints.push(match.index);
        count++;
    }
    return {
        count,
        at(index) {
            pattern.lastIndex = checkpoints[Math.floor(index/256)];
            for (let i = 0; i <= index%256; i++) match = pattern.exec(text);
            return [match.index,pattern.lastIndex];
        }
    };
}

function button(id, text, title) {
    const node = document.createElement("button");
    node.type = "button";
    node.id = id;
    node.textContent = text;
    node.title = title;
    node.setAttribute("aria-label", title);
    return node;
}

export function documentFind() {
    const editor = document.getElementById("editor");
    const body = document.getElementById("body");
    const reader = document.getElementById("reader");
    const open = button("findOpen","查找","文档内查找 Ctrl / ⌘ + F");
    editor.querySelector(".foot").append(open);
    const bar = document.createElement("div");
    bar.id = "findBar";
    bar.hidden = true;
    bar.setAttribute("role","search");
    const input = document.createElement("input");
    input.id = "findText";
    input.type = "search";
    input.maxLength = 512;
    input.autocomplete = "off";
    input.placeholder = "在当前正文中查找";
    input.setAttribute("aria-label",input.placeholder);
    const count = document.createElement("span");
    count.id = "findCount";
    count.setAttribute("role","status");
    const prev = button("findPrevious","↑","上一处 Shift + F3");
    const next = button("findNext","↓","下一处 F3");
    const close = button("findClose","×","关闭查找 Esc");
    bar.append(input,count,prev,next,close);
    reader.before(bar);

    // Use a detached-from-editor text mirror for wrapped textarea geometry.
    // Both modes draw non-interactive overlays; the reader DOM stays intact.
    const mirror = document.createElement("div");
    mirror.id = "findMirror";
    const overlay = document.createElement("div");
    overlay.id = "findOverlay";
    for (const node of [mirror,overlay]) node.setAttribute("aria-hidden","true");
    let source, sourceIndex, hits, current, range, origin, frame;
    function sizeMirror() {
        const style = getComputedStyle(body);
        for (const key of ["font","lineHeight","letterSpacing","wordSpacing","tabSize","padding","direction","textAlign"]) {
            mirror.style[key] = style[key];
        }
        mirror.style.width = body.clientWidth + "px";
    }
    function paint() {
        frame = null;
        overlay.replaceChildren();
        if (!range || bar.hidden) return;
        const box = source.getBoundingClientRect();
        const offsetX = source === body ? box.left + body.clientLeft - body.scrollLeft : 0;
        const offsetY = source === body ? box.top + body.clientTop - body.scrollTop : 0;
        for (const rect of range.getClientRects()) {
            const left = Math.max(box.left,offsetX+rect.left);
            const right = Math.min(box.right,offsetX+rect.right);
            const top = Math.max(box.top,offsetY+rect.top);
            const bottom = Math.min(box.bottom,offsetY+rect.bottom);
            if (left >= right || top >= bottom) continue;
            const mark = document.createElement("span");
            Object.assign(mark.style,{left:left+"px",top:top+"px",width:(right-left)+"px",height:(bottom-top)+"px"});
            overlay.append(mark);
        }
    }
    function schedule() {
        if (range && !frame) frame = requestAnimationFrame(paint);
    }
    const resize = new ResizeObserver(() => {
        if (source === body && mirror.isConnected) sizeMirror();
        schedule();
    });
    function focusMatch(index) {
        const n = hits?.count || 0;
        current = n ? (index+n)%n : -1;
        prev.disabled = next.disabled = !n;
        count.textContent = (current+1)+" / "+n;
        range = null;
        overlay.replaceChildren();
        delete bar.dataset.match;
        if (!n) return;
        const [start,end] = hits.at(current);
        if (source === body) {
            if (!mirror.isConnected) {
                mirror.textContent = body.value;
                document.body.append(mirror);
                sizeMirror();
            }
            body.setSelectionRange(start,end);
            range = document.createRange();
            range.setStart(mirror.firstChild,start);
            range.setEnd(mirror.firstChild,end);
            const rect = range.getBoundingClientRect();
            body.scrollTop = rect.top - (body.clientHeight-rect.height)/2;
        } else {
            range = sourceIndex.range(start,end);
            // Preformatted code and wide tables can scroll independently.
            for (let node = (range.startContainer || range).parentElement; node && node !== reader; node = node.parentElement) {
                if (node.scrollWidth <= node.clientWidth) continue;
                const rect = range.getBoundingClientRect();
                node.scrollLeft += rect.left-node.getBoundingClientRect().left-(node.clientWidth-rect.width)/2;
            }
            const rect = range.getBoundingClientRect();
            reader.scrollTop += rect.top-reader.getBoundingClientRect().top-(reader.clientHeight-rect.height)/2;
        }
        bar.dataset.match = sourceIndex.text.slice(start,end);
        schedule();
    }
    // Lazy images may replace a placeholder text node while the bar is open.
    // Only rebuild on the next navigation, so loading media never hijacks scroll.
    const changes = new MutationObserver(() => {
        if (source === reader) {
            sourceIndex = null;
            if (range && !reader.contains(range.startContainer || range)) {
                range = null;
                overlay.replaceChildren();
            } else schedule();
        }
    });
    function search(reverse = false) {
        if (bar.hidden) return;
        if (!sourceIndex) sourceIndex = readerIndex(reader);
        hits = input.value ? matches(sourceIndex.text,input.value) : null;
        focusMatch(reverse ? -1 : 0);
    }
    function reset() {
        if (bar.hidden) return;
        resize.disconnect();
        changes.disconnect();
        source.removeEventListener("scroll",schedule,true);
        cancelAnimationFrame(frame);
        mirror.remove();
        mirror.replaceChildren();
        overlay.remove();
        overlay.replaceChildren();
        source = sourceIndex = hits = range = frame = origin = null;
        delete bar.dataset.match;
        bar.hidden = true;
    }
    function show(reverse = false) {
        if (editor.hidden || editor.inert) return;
        if (bar.hidden) {
            origin = document.activeElement;
            bar.hidden = false;
            source = body.hidden ? reader : body;
            sourceIndex = source === body ? {text:body.value} : readerIndex(reader);
            document.body.append(overlay);
            source.addEventListener("scroll",schedule,true);
            resize.observe(source);
            if (source === reader) changes.observe(reader,{subtree:true,childList:true,characterData:true});
        }
        input.focus();
        input.select();
        search(reverse);
    }
    function dismiss() {
        const target = origin;
        reset();
        target?.focus({preventScroll:true});
    }
    open.onclick = () => show();
    close.onclick = dismiss;
    input.oninput = event => { if (!event.isComposing) search(); };
    input.oncompositionend = () => search();
    function step(reverse) {
        if (bar.hidden) show(reverse);
        else if (!sourceIndex) search(reverse);
        else focusMatch(current + (reverse ? -1 : 1));
    }
    next.onclick = () => step(false);
    prev.onclick = () => step(true);
    body.addEventListener("input",reset);
    document.addEventListener("keydown", event => {
        if (event.isComposing || editor.hidden || document.querySelector("dialog[open]")) return;
        const combo = event.ctrlKey || event.metaKey;
        if (combo && !event.shiftKey && !event.altKey && event.key.toLowerCase() === "f") {
            event.preventDefault();
            show();
        } else if (!combo && !event.altKey && (event.key === "F3" || (event.key === "Enter" && event.target === input))) {
            event.preventDefault();
            step(event.shiftKey);
        } else if (event.key === "Escape" && !bar.hidden) {
            event.preventDefault();
            dismiss();
        }
    });
    return {reset};
}
