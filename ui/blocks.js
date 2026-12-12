import {editorCommand} from "./editor-command.js";
import { openMultiBlock } from "./multiblock.js";
import { inlineLeaf, rangePreview, mathControls, mathField, mathError } from "./inline-edit.js";
import { tableEditor } from "./table-edit.js";

const $ = id => document.getElementById(id);
const types = {
    NodeParagraph: "段落", NodeHeading: "标题", NodeList: "列表",
    NodeTable: "表格", NodeCodeBlock: "代码", NodeBlockquote: "引用",
    NodeListItem: "列表项", NodeSuperBlock: "超级块", NodeCallout: "提示", NodeMathBlock: "公式", NodeAttributeView: "数据库",
};

const isParagraph = block => ["NodeParagraph","NodeHeading"].includes(block?.Type);
const containers = new Set(["NodeList","NodeListItem","NodeBlockquote","NodeSuperBlock","NodeCallout"]);

// Index actual JSON children, including list/task and layout markers. A leaf
// inside an image, table projection or unknown wrapper is not a paragraph.
function nestedParagraph(doc, leaf) {
    const path = leaf.empty ? leaf.path : leaf.path.slice(0,-1);
    if (path.length < 2 || path.length > 63) return;
    let parent = doc;
    const labels = [];
    for (const i of path.slice(0,-1)) {
        const node = parent.Children[i];
        if (!containers.has(node.Type) || !node.ID || node.Properties?.fold === "1" ||
            (parent.Type === "NodeList") !== (node.Type === "NodeListItem")) return;
        labels.push(types[node.Type] + " " + (i+1));
        parent = node;
    }
    const at = path.at(-1), block = parent.Children[at];
    if (parent.Type === "NodeList" || !isParagraph(block) || !block.ID || block.Properties?.fold === "1") return;
    const title = types[block.Type] + " " + (at+1);
    return {path, at, block, previous:parent.Children[at-1], label:[...labels,title].join(" › ")};
}

function leaves(node, path, result, skipTable, parent) {
    if (skipTable && node.Type === "NodeTable") return skipTable();
    const children = node.Children || [];
    let leaf;
    if (["NodeText", "NodeTextMark", "NodeMathBlockContent"].includes(node.Type)) {
        leaf = inlineLeaf(node, parent);
    } else if (["NodeCodeBlockCode", "NodeCodeSpanContent"].includes(node.Type)) {
        leaf = {value:node.Data ?? "", label:"文本"};
    } else if (!children.length && ["NodeParagraph", "NodeHeading"].includes(node.Type)) {
        leaf = {value:"", label:types[node.Type], plain:true, empty:true};
    }
    if (typeof leaf?.value === "string") result.push({...leaf, path});
    children.forEach((child, i) => leaves(child, [...path, i], result, skipTable, node));
}

export function blockEditor(api, onSaved) {
    const panel = $("blockEditor");
    let key, doc, index, pending = false;
    let activeField, table, readRange, nested;
    const position = () => nested?.path ?? index;
    const fields = new Map();
    const undo = [], redo = [];
    const controls = document.createElement("div");
    controls.className = "row";
    const split = panel.querySelector(".split");
    $("blockCancel").before(controls);
    function control(id, label, title, click) {
        const button = document.createElement("button");
        button.id = id;
        button.textContent = label;
        button.title = title;
        button.onclick = click;
        controls.append(button);
        return button;
    }
    const undoButton = control("blockUndo", "撤销", "撤销已保存的块操作（Ctrl / ⌘ + Z）", () => replay(undo, redo));
    const redoButton = control("blockRedo", "重做", "重做块操作（Ctrl / ⌘ + Shift + Z）", () => replay(redo, undo));
    const commitButton = control("blockCommit", "保存", "保存当前块并继续编辑", () => apply([], position()));

    control("blockCommand", "选区命令", "仅授权当前选区。全选单个文字片段的段落或标题可使用块菜单。", () => {
        const area=activeField, leaf=fields.get(area);
        if (!leaf || (!leaf.basic && !leaf.empty) || !isParagraph(doc.Children[index]) ||
            leaf.path.length>2 || readRange?.()) {
            $("blockError").textContent = "请在顶层段落或标题的单个普通文字或基础样式文本框内选择文字或光标。";
            return;
        }
        const start=area.selectionStart, end=area.selectionEnd;
        perform(async () => {
            if (changes().length) throw Error("请先保存当前块的修改，再使用选区命令。");
            const parent=doc.Children[index];
            const block=parent.Children?.length===1 && /^\d{14}-[a-z0-9]{7}$/.test(parent.ID) &&
                leaf.path.length===2 && leaf.path[1]===0 &&
                start===0 && end>0 && end===area.value.length ?
                {kind:"click-blockicon",id:parent.ID,block_type:parent.Type} : null;
            const result=await editorCommand(api,{...key,path:leaf.path,start,end,text:area.value.slice(start,end)},block);
            if (!result) return;
            const previous={version:key.revision,position:position()};
            key.revision=result.revision;
            undo.push(previous);
            redo.length=0;
            await afterWrite(index,false);
        });
    });

    function finishOperation() {
        // Each edit or restore creates a new revision. Both stacks share the
        // latest 30 history entries retained by the SQLite update trigger.
        for (const stack of [undo, redo]) {
            while (stack.length && stack[0].version < key.revision - 30) stack.shift();
        }
        undoButton.disabled = split.inert || !undo.length;
        redoButton.disabled = split.inert || !redo.length;
        commitButton.disabled = $("blockSave").disabled = split.inert;
        pending = panel.inert = false;
        if (panel.open && !panel.contains(document.activeElement)) panel.focus({preventScroll:true});
    }

    function activate(area) {
        activeField = area;
        nested = fields.get(area)?.paragraph;
        const block = doc.Children[index];
        if (isParagraph(block)) return;
        $("paragraphScope").textContent = nested
            ? nested.label + " · 仅编辑同一容器内的段落"
            : "点入一段文字，可在原容器内拆分、合并或设置跨段格式";
        $("paragraphScope").title = nested?.block.ID || "";
        $("multiBlockOpen").disabled = !nested;
        $("splitBlock").disabled = !nested;
        $("joinPrevious").disabled = nested?.block.Type !== "NodeParagraph" || !isParagraph(nested.previous);
        $("joinPrevious").title = nested?.previous?.Type === "NodeHeading"
            ? "并入上一标题，保留标题级别" : "并入同一容器中的上一段";
    }

    function select(targetPosition) {
        const path = Array.isArray(targetPosition) ? targetPosition : null;
        const position = Math.max(0, Math.min(path ? path[0] : targetPosition, doc.Children.length - 1));
        const row = position === index ? table?.row : undefined;
        table = null;
        index = position;
        const block = doc.Children[position];
        const editable = isParagraph(block);
        nested = null;
        $("paragraphScope").hidden = true;
        $("joinPrevious").title = "将当前段落并入上一段";
        $("docBookmark").value = doc.Properties?.bookmark || "";
        $("blockBookmark").value = block?.Properties?.bookmark || "";
        $("blockBookmark").disabled = !block?.ID;
        $("tag").disabled = !editable;
        $("paragraphTools").hidden = !editable;
        $("multiBlockOpen").disabled = !editable;
        $("splitBlock").disabled = !editable || !block.ID;
        $("joinPrevious").disabled = block?.Type !== "NodeParagraph" || doc.Children[index - 1]?.Type !== "NodeParagraph";
        $("tag").value = "";
        appendMath.disabled = $("level").disabled = $("ref").disabled = !editable;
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
        readRange = null;
        $("formats").hidden = $("tag").hidden = block?.Type === "NodeTable";
        if (block?.Type === "NodeTable") {
            table = tableEditor(pane, block, index, edit => apply([edit], index), row);
            $("deleteBlock").disabled = !table || table.rich;
            return;
        }
        const fragments = [];
        let hasTable = false;
        if (block) leaves(block, [index], fragments, () => { hasTable = true; });
        if (hasTable) {
            $("deleteBlock").disabled = true;
            pane.append("嵌套表格只读。仅支持编辑顶层普通表格。");
        }
        let target;
        for (const leaf of fragments) {
            const label = document.createElement("label");
            label.textContent = leaf.label;
            const area = document.createElement("textarea");
            if (!editable) {
                const paragraph = nestedParagraph(doc, leaf);
                if (paragraph) {
                    leaf.paragraph = paragraph;
                    area.dataset.paragraph = paragraph.path.join(".");
                    area.dataset.block = paragraph.block.ID;
                    label.textContent = paragraph.label + " · " + leaf.label;
                    $("paragraphTools").hidden = $("paragraphScope").hidden = false;
                    if (!target && path?.join(".") === area.dataset.paragraph) target = area;
                }
            }
            area.value = leaf.value;
            // Compare with the WebView’s newline-normalized initial value.
            leaf.initial = area.value;
            area.rows = Math.min(14, Math.max(2, leaf.value.split("\n").length));
            label.append(area);
            area.onfocus = () => activate(area);
            fields.set(area, leaf);
            pane.append(label);
            if (leaf.math) mathField(area, pane, leaf.math);
        }
        if (!$("paragraphScope").hidden) {
            activate(target);
            target?.scrollIntoView({block:"nearest"});
        }
        readRange = rangePreview(pane, fields, () => activate(null));
        if (!hasTable && !fragments.length) pane.textContent = "此块没有可编辑的文本。未识别的字段会保留在文档中。";
    }

    function changes() {
        const edits = table?.changes() ?? [];
        for (const [area, leaf] of fields) {
            if (area.value === leaf.initial) continue;
            if (leaf.math) edits.push({kind:"math", edit:{kind:"replace", path:leaf.path, source:area.value}});
            else edits.push({kind: "text", path: leaf.path, text: area.value});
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
        select(position);
    }

    async function perform(operation) {
        if (pending || split.inert) return;
        pending = panel.inert = true;
        $("blockError").textContent = "";
        try {
            await operation();
            return true;
        } catch (e) {
            // A write may have committed before a reload failed. Never replay
            // stale input or block paths against the newly committed revision.
            $("blockError").textContent = (split.inert ? "操作已保存，请关闭后重新打开块编辑器。" : "") + String(e);
            return split.inert;
        } finally {
            finishOperation();
        }
    }

    async function afterWrite(position, close) {
        split.inert = true;
        await onSaved(key.id);
        if (close) panel.close();
        else await load(position);
        split.inert = false;
    }

    function apply(extra, next, close = false) {
        return perform(async () => {
            for (const [area, leaf] of fields) {
                if (leaf.math && area.value !== leaf.initial) {
                    const error = mathError(area.value, leaf.math === "inline");
                    if (error) throw new Error(error);
                }
            }
            const edits = [...changes(), ...extra];
            if (!edits.length) {
                if (close) panel.close();
                else select(next);
                return;
            }
            const previous = {version:key.revision, position:position()};
            key.revision = await api("edit", {...key, edits});
            undo.push(previous);
            redo.length = 0;
            await afterWrite(next, close);
        });
    }

    function replay(source, destination) {
        if (!source.length) return;
        return perform(async () => {
            if (changes().length) {
                $("blockError").textContent = "当前块有未保存的修改，请先点「保存」，或在文本框内撤销输入。";
                return;
            }
            const target = source.at(-1);
            const previous = {version:key.revision, position:position()};
            key.revision = await api("restore", {...key, version:target.version});
            source.pop();
            destination.push(previous);
            await afterWrite(target.position, false);
        });
    }

    function selectionEdit(style) {
        const selected = readRange?.();
        if (selected?.error) {
            $("blockError").textContent = selected.error;
            return;
        }
        if (selected?.kind === "format_range") {
            if (style) return apply([{...selected, style}], selected.parent.length > 1 ? selected.parent : index);
            $("blockError").textContent = "转为公式时请选择同一个普通文本片段中的文字。";
            return;
        }
        const area = selected?.area ?? activeField;
        const leaf = fields.get(area);
        const start = selected?.start ?? area?.selectionStart;
        const end = selected?.end ?? area?.selectionEnd;
        if (!leaf || start === end) {
            $("blockError").textContent = style ? "请先在预览或文本框中选中文字。" : "请在普通文本中选中公式源码。";
            return;
        }
        // An empty paragraph gains a text child before the selection edit.
        const path = leaf.empty ? [...leaf.path, 0] : leaf.path;
        if (style) {
            if (!leaf.basic && !leaf.empty) {
                $("blockError").textContent = "只能为普通文字和基础样式片段设置格式。";
                return;
            }
            return apply([{kind:"format", path, start, end, style}], position());
        }
        if (!leaf.plain || (!leaf.basic && !leaf.empty)) {
            $("blockError").textContent = "只能将普通文本选区转为行内公式。";
            return;
        }
        const error = mathError(area.value.slice(start, end), true);
        if (error) $("blockError").textContent = error;
        else apply([{kind:"math", edit:{kind:"convert", path, start, end}}], index);
    }
    for (const button of $("formats").querySelectorAll("button[data-style]")) {
        button.onmousedown = event => event.preventDefault();
        button.onclick = () => selectionEdit(button.dataset.style);
    }
    $("multiBlockOpen").onclick = () => {
        $("blockError").textContent = "";
        openMultiBlock({doc, index:nested?.at ?? index, parent:nested?.path.slice(0,-1),
            edits:changes(), apply:(edit, position) => apply([edit], position)});
    };
    $("splitBlock").onmousedown = event => event.preventDefault();
    $("splitBlock").onclick = async () => {
        const area = activeField;
        const leaf = fields.get(area);
        if (!leaf || (!leaf.empty && (!leaf.basic || (!nested && leaf.path.length !== 2))) ||
            area.selectionStart !== area.selectionEnd || readRange?.()) {
            $("blockError").textContent = "请先在普通文字或基础样式的文本框内放置光标，勿选中文字。";
            return;
        }
        const path = leaf.empty && area.value ? [...leaf.path, 0] : leaf.path;
        const next = nested ? [...nested.path.slice(0,-1),nested.at+1] : index+1;
        const kind = nested ? "split_nested" : "split_block";
        if (await apply([{kind, path, offset:area.selectionStart}], next) && !split.inert) {
            const first = Array.isArray(next) ? activeField : fields.keys().next().value;
            first?.focus();
            first?.setSelectionRange(0, 0);
        }
    };
    $("joinPrevious").onclick = () => {
        if (!nested) return apply([{kind:"join_previous",index}],index-1);
        const next = [...nested.path.slice(0,-1),nested.at-1];
        return apply([{kind:"join_nested",path:nested.path}],next);
    };
    $("up").onclick = () => apply([{kind: "move", index, to: index - 1}], index - 1);
    $("down").onclick = () => apply([{kind: "move", index, to: index + 1}], index + 1);
    $("insert").onclick = () => {
        const at = Math.min(index + 1, doc.Children.length);
        apply([{kind: "insert", index: at, text: "", level: 0}], at);
    };
    const insertTable = document.createElement("button");
    insertTable.id = "insertTable";
    insertTable.textContent = "＋ 插入表格";
    insertTable.title = "在下方插入含表头、2 行数据和 3 列的普通表格";
    insertTable.onclick = () => {
        const at = Math.min(index + 1, doc.Children.length);
        apply([{kind:"table", edit:{kind:"create", index:at, rows:2, columns:3}}], at);
    };
    $("insert").after(insertTable);
    const appendMath = mathControls((inline, source) => {
        const at = inline ? index : Math.min(index + 1, doc.Children.length);
        return apply([{kind:"math", edit:{kind:inline ? "append" : "create", index:at, source}}], at);
    }, () => selectionEdit(null));
    $("deleteBlock").onclick = () => {
        if (confirm("删除所选顶层块及其全部子块？可以从历史版本恢复。")) apply([{kind: "delete", index}], index);
    };
    $("ref").onclick = () => {
        const target = prompt("目标块 ID")?.trim();
        if (!target) return;
        const label = prompt("引用文字", target);
        if (label) apply([{kind: "reference", index, target, label}], index);
    };
    $("blockSave").onclick = () => apply([], index, true);
    $("blockCancel").onclick = () => {
        if (!pending && (split.inert || !changes().length || confirm("放弃当前块尚未保存的修改？"))) panel.close();
    };
    panel.oncancel = event => {
        event.preventDefault();
        $("blockCancel").click();
    };
    panel.onkeydown = event => {
        if (event.isComposing || event.altKey || !(event.metaKey || event.ctrlKey)) return;
        const shortcut = event.key.toLowerCase();
        if (shortcut === "enter" && !event.shiftKey && fields.has(event.target) && !$("splitBlock").disabled) {
            event.preventDefault();
            event.stopPropagation();
            if (!event.repeat) $("splitBlock").click();
        } else if (shortcut === "s") {
            event.preventDefault();
            event.stopPropagation();
            apply([], index, true);
        } else if (["z","y"].includes(shortcut) && !event.target.closest("textarea,input,[contenteditable]")) {
            event.preventDefault();
            event.stopPropagation();
            if (shortcut === "y" || event.shiftKey) redoButton.click();
            else undoButton.click();
        }
    };
    return async identity => {
        if (key?.id !== identity.id || key.revision !== identity.revision) {
            undo.length = redo.length = 0;
        }
        table = null;
        key = {...identity};
        $("blockError").textContent = "";
        pending = panel.inert = true;
        split.inert = false;
        $("blockList").replaceChildren();
        $("fields").replaceChildren();
        panel.showModal();
        try { await load(0); }
        catch (error) { panel.close(); throw error; }
        finally {
            finishOperation();
        }
    };
}
