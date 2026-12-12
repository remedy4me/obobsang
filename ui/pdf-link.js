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
