// Lute emits escaped text marks. Decode common entities once into text, never
// pass the title or Kramdown source to an HTML parser.
const named = new Map(Object.entries({
    amp:"&", lt:"<", gt:">", quot:'"', apos:"'", nbsp:"\u00a0", copy:"©", reg:"®"
}));

function decode(value) {
    if (typeof value !== "string") return "";
    return value.replace(/&(#(?:[xX][a-fA-F0-9]{1,6}|[0-9]{1,7})|[a-zA-Z]{2,8});/g,(literal,key) => {
        if (key[0] !== "#") return named.get(key) ?? literal;
        const code = key[1].toLowerCase() === "x" ? parseInt(key.slice(2),16) : Number(key.slice(1));
        return code > 0 && code <= 0x10ffff && (code < 0xd800 || code > 0xdfff)
            ? String.fromCodePoint(code) : "\ufffd";
    });
}

export function richMark(node) {
    const types = new Set(String(node.TextMarkType || "").split(/\s+/));
    const math = types.has("inline-math");
    const reference = types.has("block-ref") && /^\d{14}-[a-z0-9]{7}$/.test(node.TextMarkBlockRefID)
        && ["d","s"].includes(node.TextMarkBlockRefSubtype);
    return {
        Type:"NodeTextMark",
        TextMarkType:[...types].join(" "),
        TextMarkTextContent:decode(node.TextMarkTextContent),
        TextMarkInlineMathContent:math ? decode(node.TextMarkInlineMathContent) : "",
        TextMarkBlockRefID:reference ? node.TextMarkBlockRefID : null,
        TextMarkAHref:types.has("a") ? node.TextMarkAHref : null
    };
}

export function renderTitle(host, nodes, mark) {
    if (!host || !Array.isArray(nodes)) return;
    host.setAttribute("role","heading");
    host.setAttribute("aria-level","1");
    const children = node => Array.isArray(node.Children) ? node.Children : [];
    for (const node of nodes) {
        switch (node.Type) {
        case "NodeText":
            host.append(node.Data || "");
            break;
        case "NodeHTMLEntity":
            host.append(decode(node.Data));
            break;
        case "NodeTextMark":
            host.append(mark(richMark(node)));
            break;
        case "NodeBackslash":
            host.append(children(node)[0]?.Data || "");
            break;
        case "NodeSoftBreak":
        case "NodeHardBreak":
        case "NodeBr":
            host.append(document.createElement("br"));
            break;
        case "NodeImage": {
            const alt = children(node).find(n => n.Type === "NodeLinkText")?.Data;
            const label = document.createElement("span");
            label.className = "rich-title-alt";
            label.textContent = alt || "图片";
            host.append(label);
            break;
        }
        case "NodeEmoji": {
            const emoji = children(node)[0];
            const unicode = emoji?.Type === "NodeEmojiUnicode" && emoji.Data;
            host.append(unicode || emoji?.Children?.find(n => n.Type === "NodeEmojiAlias")?.Data || "");
            break;
        }
        }
    }
    if (!host.textContent.trim()) host.replaceChildren("无标题");
}

function openSource(text) {
    const panel = document.createElement("dialog");
    panel.id = "richSourceDialog";
    const header = document.createElement("div");
    header.className = "row";
    const title = document.createElement("h3");
    title.id = "richSourceHeading";
    title.textContent = "单元格 Kramdown 源文";
    panel.setAttribute("aria-labelledby",title.id);
    const close = document.createElement("button");
    close.type = "button";
    close.id = "richSourceClose";
    close.textContent = "关闭";
    close.onclick = () => panel.close();
    header.append(title,close);
    const source = document.createElement("pre");
    source.id = "richSourceText";
    source.tabIndex = 0;
    source.textContent = text;
    panel.append(header,source);
    panel.onclose = () => panel.remove();
    document.body.append(panel);
    panel.showModal();
}

export function richCell(cell, node, build) {
    const source = node.TableCellRich;
    if (source?.spec !== 1 || source.format !== "kramdown" || typeof source.content !== "string") return false;
    cell.classList.add("rich-cell");
    const projection = document.createElement("div");
    projection.className = "rich-projection";
    // The document IPC already decoded marks in this projection. Only the
    // separate inline title source above still needs entity decoding.
    for (const child of node.Children || []) projection.append(build(child));
    if (!projection.hasChildNodes()) projection.textContent = "暂无行内预览";
    const button = document.createElement("button");
    button.type = "button";
    button.className = "rich-source-open";
    button.title = "此处为保存时的预览，最新内容请查看单元格 Kramdown 源文";
    button.setAttribute("aria-label",button.title);
    button.setAttribute("aria-haspopup","dialog");
    button.onclick = () => openSource(source.content);
    cell.append(projection,button);
    return true;
}
