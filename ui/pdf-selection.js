// Helpers take viewport-relative boxes. The native side converts each page
// with its own CropBox and rotation, including pages of different sizes.
export function capture(frames, selection) {
    if (!selection?.rangeCount || selection.isCollapsed) return;
    const range = selection.getRangeAt(0);
    const inside = node => frames.some(f => f.layer.contains(node));
    if (!inside(range.startContainer) || !inside(range.endContainer)) return;
    const pages = [], texts = [];
    let count = 0;
    for (const {layer, data} of frames) {
        const rects = [], words = [];
        for (let i=0; i<data.image.words.length; ++i) {
            const text = layer.children[i].firstChild.firstChild;
            if (!range.intersectsNode(text) ||
                (text === range.endContainer && !range.endOffset) ||
                (text === range.startContainer && range.startOffset === text.length)) continue;
            if (++count > 512) throw Error("每次最多高亮 512 个词，请缩小选区。");
            const word = data.image.words[i];
            rects.push(word.rect);
            words.push(word.text);
        }
        if (rects.length) {
            pages.push({page:data.page, rects});
            texts.push(words.join(" "));
        }
    }
    if (pages.length) return {pages,area:false,text:texts.join("\n")
        .replace(/([A-Za-z])[-\u00ad]\n(?=[A-Za-z])/g,"$1")
        .replace(/([A-Za-z])\n(?=[A-Za-z])/g,"$1 ").replace(/[\0\n]/g,"")};
}

// Both drag directions work. The gutter is never included in either page.
export function regions(frames, [x,y], [u,v]) {
    const out = [];
    const clamp = n => Math.max(0,Math.min(1,n));
    for (const {sheet,data} of frames) {
        const {left,top,width,height} = sheet.getBoundingClientRect();
        if (!width || !height) continue;
        const l = clamp((Math.min(x,u)-left)/width), t = clamp((Math.min(y,v)-top)/height);
        const r = clamp((Math.max(x,u)-left)/width), b = clamp((Math.max(y,v)-top)/height);
        if (r-l>=0.003 && b-t>=0.003) out.push({page:data.page,rects:[[l,t,r,b]]});
    }
    return out;
}

// Join nearby pieces of a line for display only. Native thresholds are in
// page units. Bound the look-back so large imported sidecars stay linear.
export function lines(rects,rotation,width,height) {
    const vertical = rotation===90 || rotation===270;
    const bounds = ([l,t,r,b]) => vertical ?
        [t*height,l*width,b*height,r*width] : [l*width,t*height,r*width,b*height];
    const merged = [];
    if (!width || !height) return rects;
    for (const rect of rects) {
        const [l,t,r,b] = bounds(rect);
        const last = merged.at(-1);
        if (last) {
            const [x,y,u,v] = bounds(last);
            const h = Math.min(v-y,b-t);
            const same = Math.min(b,v)-Math.max(t,y)>=0.8*h && Math.abs(t+b-y-v)<=0.5*h &&
                Math.max(l,x)<=Math.min(r,u)+0.25*h;
            if (same || (x<=l && y<=t && u>=r && v>=b) || (x>=l && y>=t && u<=r && v<=b)) {
                merged[merged.length-1] = rect.map((n,i) => i<2 ? Math.min(n,last[i]) : Math.max(n,last[i]));
                continue;
            }
        }
        merged.push(rect);
    }
    return merged;
}

// Textarea values normalize CRLF. Compare with the initial DOM value, so
// changing the color never rewrites an imported label or unknown extensions.
export function patch(entry, baseline, text, color, border, region) {
    if (!entry?.editable) return;
    const diff = {};
    if (!entry.fixed_label && text!==baseline) diff.text=text;
    if (entry.color!==color) diff.color=color;
    if (entry.border!==border) diff.border=border;
    if (region) diff.region=region;
    return Object.keys(diff).length ? diff : undefined;
}

export function removalMessage(impact) {
    const parts = ["删除整条批注？"];
    if (impact.blocks) parts.push(impact.blocks+" 个引用块将无法定位此批注，原文保留。");
    if (impact.mentions) parts.push("另有 "+impact.mentions+" 篇文档可能涉及此标识。");
    if (impact.archived) parts.push("回收站、导入原文或历史中另有 "+impact.archived+" 条相关记录。");
    if (impact.related) parts.push("将移除 "+impact.related+" 个手动关联。");
    if (impact.hidden) parts.push("未检查关闭或移至回收站的笔记本。");
    return parts.join(" ");
}
