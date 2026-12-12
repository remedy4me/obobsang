const $ = id => document.getElementById(id);
const types = {
    NodeParagraph: "段落", NodeHeading: "标题", NodeList: "列表",
    NodeTable: "表格", NodeCodeBlock: "代码", NodeBlockquote: "引用",
    NodeCallout: "提示", NodeMathBlock: "公式", NodeAttributeView: "数据库",
};

function leaves(node, path, result) {
    const children = node.Children || [];
    let value;
    if (["NodeText", "NodeCodeBlockCode", "NodeCodeSpanContent", "NodeMathBlockContent"].includes(node.Type)) {
        value = node.Data ?? "";
    } else if (node.Type === "NodeTextMark") {
        value = node.TextMarkTextContent;
    } else if (!children.length && ["NodeParagraph", "NodeHeading"].includes(node.Type)) {
        value = "";
    }
    if (typeof value === "string") {
        result.push({path, value, label: node.TextMarkType || types[node.Type] || "文本"});
    }
    children.forEach((child, i) => leaves(child, [...path, i], result));
}

export function blockEditor(api, onSaved) {
    const panel = $("blockEditor");
    let key, doc, index, pending = false;
    let activeField;
    const fields = new Map();

    function select(position) {
        index = position;
        const block = doc.Children[position];
        const editable = ["NodeParagraph", "NodeHeading"].includes(block?.Type);
        $("docBookmark").value = doc.Properties?.bookmark || "";
        $("blockBookmark").value = block?.Properties?.bookmark || "";
        $("blockBookmark").disabled = !block?.ID;
        $("tag").disabled = !editable;
        $("tag").value = "";
        $("level").disabled = $("ref").disabled = !editable;
        $("level").value = String(block?.HeadingLevel || 0);
        $("up").disabled = index <= 0;
        $("down").disabled = index >= doc.Children.length - 1;
        $("deleteBlock").disabled = !block;
        $("blockId").textContent = block?.ID || "无独立 ID";
        const list = $("blockList").children;
        for (let i = 0; i < list.length; i++) {
            list[i].setAttribute("aria-current", String(i === index));
        }
        list[index]?.scrollIntoView({block: "nearest"});
        const pane = $("fields");
        pane.replaceChildren();
        fields.clear();
        activeField = null;
        const fragments = [];
        if (block) leaves(block, [index], fragments);
        for (const leaf of fragments) {
            const label = document.createElement("label");
            label.textContent = leaf.label;
            const area = document.createElement("textarea");
            area.value = leaf.value;
            area.rows = Math.min(14, Math.max(2, leaf.value.split("\n").length));
            label.append(area);
            area.onfocus = () => { activeField = area; };
            fields.set(area, leaf);
            pane.append(label);
        }
        if (!fragments.length) pane.textContent = "此块没有可编辑的文本。未识别的字段会保留在文档中。";
    }

    function changes() {
        const edits = [];
        for (const [area, leaf] of fields) {
            if (area.value !== leaf.value) edits.push({kind: "text", path: leaf.path, text: area.value});
        }
        if (!$("level").disabled && Number($("level").value) !== (doc.Children[index].HeadingLevel || 0)) {
            edits.push({kind: "heading", index, level: Number($("level").value)});
        }
        for (const [field, pos, node] of [["docBookmark", null, doc], ["blockBookmark", index, doc.Children[index]]]) {
            const label = $(field).value;
            if (!$(field).disabled && label !== (node.Properties?.bookmark || "")) {
                edits.push({kind:"bookmark", index:pos, label});
            }
        }
        const tag = $("tag").value.trim();
        if (tag) edits.push({kind:"tag", index, label:tag});
        return edits;
    }

    async function load(position) {
        doc = await api("document", key);
        const nodes = doc.Children.map((node, i) => {
            const button = document.createElement("button");
            const fragments = [];
            leaves(node, [i], fragments);
            const prefix = types[node.Type] || node.Type;
            button.textContent = (i + 1) + " · " + prefix + "　" + fragments.map(f => f.value).join("").slice(0, 64);
            button.onclick = () => apply([], i);
            return button;
        });
        $("blockList").replaceChildren(...nodes);
        select(Math.max(0, Math.min(position, nodes.length - 1)));
    }

    async function apply(extra, next, close = false) {
        if (pending) return;
        pending = true;
        panel.inert = true;
        $("blockError").textContent = "";
        try {
            const edits = [...changes(), ...extra];
            if (edits.length) {
                key.revision = await api("edit", {...key, edits});
                await onSaved(key.id);
            }
            if (close) panel.close();
            else if (edits.length) await load(next);
            else select(next);
        } catch (e) {
            $("blockError").textContent = String(e);
        } finally {
            panel.inert = false;
            pending = false;
        }
    }

    for (const button of $("formats").querySelectorAll("button")) {
        button.onmousedown = event => event.preventDefault();
        button.onclick = () => {
            const leaf = fields.get(activeField);
            if (!leaf || activeField.selectionStart === activeField.selectionEnd) {
                $("blockError").textContent = "请先在一个文本框中选中要设置格式的文字";
                return;
            }
            // Empty paragraphs gain a text child when the first edit is applied.
            const path = leaf.path.length === 1 ? [...leaf.path, 0] : leaf.path;
            apply([{kind:"format", path, start:activeField.selectionStart,
                end:activeField.selectionEnd, style:button.dataset.style}], index);
        };
    }
    $("up").onclick = () => apply([{kind: "move", index, to: index - 1}], index - 1);
    $("down").onclick = () => apply([{kind: "move", index, to: index + 1}], index + 1);
    $("insert").onclick = () => {
        const at = Math.min(index + 1, doc.Children.length);
        apply([{kind: "insert", index: at, text: "", level: 0}], at);
    };
    $("deleteBlock").onclick = () => {
        if (confirm("删除所选块及其全部子块？可以从历史版本恢复。")) apply([{kind: "delete", index}], index);
    };
    $("ref").onclick = () => {
        const target = prompt("目标块 ID")?.trim();
        if (!target) return;
        const label = prompt("引用文字", target);
        if (label) apply([{kind: "reference", index, target, label}], index);
    };
    $("blockSave").onclick = () => apply([], index, true);
    $("blockCancel").onclick = () => {
        if (!pending && (!changes().length || confirm("放弃当前块尚未保存的修改？"))) panel.close();
    };
    panel.oncancel = event => {
        event.preventDefault();
        $("blockCancel").click();
    };
    panel.onkeydown = event => {
        if ((event.metaKey || event.ctrlKey) && event.key.toLowerCase() === "s") {
            event.preventDefault();
            event.stopPropagation();
            apply([], index, true);
        }
    };
    return async identity => {
        key = identity;
        $("blockError").textContent = "";
        panel.showModal();
        try { await load(0); }
        catch (error) { panel.close(); throw error; }
    };
}
