// Pointer capture keeps card movement separate from the native file drop target.
// Use viewport coordinates for both hit testing and the insertion marker.
export function dragHandle(label, host, card, zone, move) {
    const grip = document.createElement("span");
    grip.className = "av-grip";
    grip.textContent = "⠿";
    grip.title = "拖动卡片";
    grip.setAttribute("aria-hidden","true");
    grip.onpointerdown = first => {
        if (first.button !== 0 || first.isPrimary === false) return;
        first.preventDefault();
        const signal = new AbortController();
        const opts = {signal:signal.signal};
        const ghost = document.createElement("div");
        ghost.className = "av-ghost";
        ghost.textContent = label || "无标题";
        let dest, after, frame, x, y;
        function clear() {
            dest?.classList.remove("drop-zone");
            after?.classList.remove("drop-after");
            dest = after = null;
        }
        function update() {
            if (!grip.isConnected || !host.closest("dialog")?.open) return cancel();
            const bounds = host.getBoundingClientRect();
            function speed(p,a,b) {
                return p<a+28 ? -10 : p>b-28 ? 10 : 0;
            }
            const dx = speed(x,bounds.left,bounds.right), dy = speed(y,bounds.top,bounds.bottom);
            if (dx || dy) host.scrollBy(dx,dy);
            clear();
            dest = document.elementFromPoint(x,y)?.closest(zone);
            if (!host.contains(dest)) dest = null;
            if (dest) {
                dest.classList.add("drop-zone");
                if (dest.dataset.group) {
                    for (const node of dest.querySelectorAll("[data-row]")) {
                        if (node.dataset.row===card.dataset.row) continue;
                        const r = node.getBoundingClientRect();
                        if (y < (r.top+r.bottom)/2) break;
                        after = node;
                    }
                    after?.classList.add("drop-after");
                }
            }
            if (dx || dy) frame = requestAnimationFrame(update);
        }
        function cancel() {
            signal.abort();
            cancelAnimationFrame(frame);
            clear();
            card.classList.remove("av-moving");
            ghost.remove();
            if (grip.hasPointerCapture(first.pointerId)) grip.releasePointerCapture(first.pointerId);
        }
        function track(event) {
            x = event.clientX;
            y = event.clientY;
            if (!ghost.isConnected) {
                if (Math.hypot(x-first.clientX,y-first.clientY)<5) return;
                host.closest("dialog").append(ghost);
                card.classList.add("av-moving");
            }
            ghost.style.transform = "translate("+x+"px,"+y+"px)";
            cancelAnimationFrame(frame);
            update();
        }
        try { grip.setPointerCapture(first.pointerId); } catch { /* Synthetic input. */ }
        window.addEventListener("pointermove",e=>{if(e.pointerId===first.pointerId) track(e);},opts);
        window.addEventListener("pointerup",e=>{
            if(e.pointerId!==first.pointerId) return;
            if (ghost.isConnected) track(e);
            const target = dest, anchor = after?.dataset.row || "";
            cancel();
            if (target) move(target,anchor);
        },opts);
        window.addEventListener("pointercancel",cancel,opts);
        window.addEventListener("blur",cancel,opts);
        window.addEventListener("keydown",e=>{
            if(e.key==="Escape") { e.preventDefault(); cancel(); }
        },opts);
        grip.addEventListener("lostpointercapture",cancel,opts);
    };
    return grip;
}
