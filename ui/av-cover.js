// Keep data: out of the WebView's image policy. Only decode small raster
// payloads supplied by gallery_cover, never a path or URL from a database.
function raster(data) {
    if (typeof data !== "string" || data.length > 2_666_700) return null;
    const header = /^data:(image\/(?:png|jpeg|gif|webp));base64,/.exec(data);
    if (!header) return null;
    const bytes = atob(data.slice(header[0].length));
    if (bytes.length > 2_000_000) return null;
    const type = header[1];
    const valid = {
        "image/png": bytes.startsWith("\x89PNG\r\n\x1a\n"),
        "image/jpeg": bytes.startsWith("\xff\xd8\xff"),
        "image/gif": bytes.startsWith("GIF87a") || bytes.startsWith("GIF89a"),
        "image/webp": bytes.startsWith("RIFF") && bytes.startsWith("WEBP",8)
    };
    if (!valid[type]) return null;
    const buffer = new Uint8Array(bytes.length);
    for (let i = 0; i < buffer.length; i++) buffer[i] = bytes.charCodeAt(i);
    return new Blob([buffer], {type});
}

async function decode(blob) {
    const url = URL.createObjectURL(blob);
    const image = new Image();
    try {
        image.src = url;
        await image.decode();
        return image;
    } finally {
        URL.revokeObjectURL(url);
    }
}

// The backend bounds input bytes and dimensions. Keep a thumbnail in the
// card so a screen of book covers doesn't retain full-resolution bitmaps.
async function thumbnail(blob, current) {
    const image = await decode(blob);
    const {naturalWidth:width, naturalHeight:height} = image;
    const scale = 720 / Math.max(width,height);
    if (scale >= 1 || !current()) return image;
    const canvas = document.createElement("canvas");
    canvas.width = Math.max(1, Math.round(width * scale));
    canvas.height = Math.max(1, Math.round(height * scale));
    canvas.getContext("2d").drawImage(image,0,0,canvas.width,canvas.height);
    image.removeAttribute("src");
    const small = await new Promise(resolve => canvas.toBlob(resolve, blob.type));
    canvas.width = 0;
    return current() ? decode(small) : null;
}

const queue = new Set();
let active = 0;

function drain() {
    while (active < 2 && queue.size) {
        const host = queue.values().next().value;
        queue.delete(host);
        if (!host.isConnected) continue;
        active++;
        host.load().finally(() => {
            active--;
            drain();
        });
    }
}

const observer = new IntersectionObserver(entries => {
    for (const {target, isIntersecting} of entries) {
        if (!isIntersecting || !target.isConnected) target.release();
        else if (!target.job && !target.childNodes.length) queue.add(target);
    }
    drain();
});

class GalleryCover extends HTMLElement {
    connectedCallback() {
        observer.observe(this);
    }

    disconnectedCallback() {
        // Sorting moves existing cards synchronously. Keep their images.
        queueMicrotask(() => {
            if (this.isConnected) return;
            observer.unobserve(this);
            this.release();
        });
    }

    release() {
        queue.delete(this);
        this.job = null;
        this.querySelector("img")?.removeAttribute("src");
        this.replaceChildren();
        delete this.dataset.state;
    }

    async load() {
        const job = this.job = Symbol();
        const current = () => this.isConnected && this.job === job;
        try {
            const data = await this.api("gallery_cover", this.request);
            if (!current()) return;
            const blob = raster(data);
            if (!blob) throw new Error();
            const image = await thumbnail(blob,current);
            if (!current()) return;
            image.alt = "卡片封面";
            this.replaceChildren(image);
            this.dataset.state = "ready";
        } catch {
            if (current()) {
                this.textContent = "本机封面不可用";
                this.dataset.state = "unavailable";
            }
        }
    }
}
customElements.define("av-cover", GalleryCover);

export function galleryCover(api, file, table, row) {
    const cover = (table.gallery || table.visual?.cards)?.cover;
    if (!cover || !row.has_cover) return null;
    const host = document.createElement("av-cover");
    host.className = "gallery-cover";
    host.api = api;
    host.request = {id:file.id, revision:table.revision, view:table.view, row:row.id};
    host.style.aspectRatio = String(cover.ratio);
    host.classList.toggle("fit", cover.fit);
    return host;
}
