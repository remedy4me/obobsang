// In a SiYuan .sy table even a covered slot has a physical cell. Check the
// complete rectangle before hiding anything, both in the reader and editor.
// A BlockDOM save can echo the exact cell properties in a leading IAL.
export function cellOffset(cell) {
    const first = cell.Children?.[0];
    if (first?.Type !== "NodeKramdownSpanIAL") return 0;
    const props = cell.Properties ?? {};
    if (Object.keys(first).length !== 2 || typeof first.Data !== "string" ||
        !first.Data.startsWith("{:") || !first.Data.endsWith("}")) return -1;
    const seen = new Set();
    const tokens = / (class|style|rowspan|colspan)="([^"]*)"/y;
    tokens.lastIndex = 2;
    while (tokens.lastIndex < first.Data.length - 1) {
        const part = tokens.exec(first.Data);
        if (!part || seen.has(part[1]) || props[part[1]] !== part[2]) return -1;
        seen.add(part[1]);
    }
    return seen.size && seen.size === Object.keys(props).length ? 1 : -1;
}

function valid(node, type) {
    if (node?.Type !== type || node.Children != null && !Array.isArray(node.Children)) return false;
    if (Object.keys(node).some(k => /^(rowspan|colspan)$/i.test(k) ||
        /^TableCellRich$/i.test(k) && (k !== "TableCellRich" || type !== "NodeTableCell"))) return false;
    const props = node.Properties ?? {};
    return typeof props === "object" && !Array.isArray(props) && Object.entries(props).every(([k, v]) => {
        if (/^custom-sy-table-rich$/i.test(k)) return type === "NodeTable" && k === "custom-sy-table-rich" && v === "1";
        if (/^(rowspan|colspan)$/i.test(k)) return type === "NodeTableCell" && /^(rowspan|colspan)$/.test(k)
            && typeof v === "string" && /^[1-9]\d*$/.test(v);
        if (/^class$/i.test(k)) return k === "class" && typeof v === "string" && (v === "fn__none" || !v.split(/\s+/).includes("fn__none"));
        if (type === "NodeTableCell" && k === "style" && typeof v === "string" && /text-align/i.test(v)) {
            const align = ["","left","center","right"][node.TableCellAlign];
            const suffix = "text-align: " + align + ";";
            const prefix = v.slice(0, -suffix.length).trimEnd();
            return !!align && v.endsWith(suffix) && (!prefix || prefix.endsWith(";") && !/text-align/i.test(prefix));
        }
        return !/^align$/i.test(k) && (!/^style$/i.test(k) || typeof v === "string" && !/text-align/i.test(v));
    });
}

const align = v => Number.isInteger(v) && v >= 0 && v <= 3;
const aligns = (a, width) => a == null || Array.isArray(a) && a.length === width && a.every(align);

export function tableGrid(block) {
    if (!valid(block, "NodeTable")) return;
    const [head, ...body] = block.Children ?? [];
    if (!valid(head, "NodeTableHead") || head.Children?.length !== 1) return;
    const rows = [head.Children[0], ...body];
    const width = rows[0]?.Children?.length;
    if (!width || width > 256 || rows.length * width > 50000 || !aligns(block.TableAligns, width)) return;
    const slots = new Array(rows.length * width);
    let rich = false;
    for (const [r, row] of rows.entries()) {
        if (!valid(row, "NodeTableRow") || row.Children?.length !== width || !aligns(row.TableAligns, width)) return;
        for (const [c, cell] of row.Children.entries()) {
            if (!valid(cell, "NodeTableCell") || cell.Data != null && cell.Data !== (r ? "td" : "th")) return;
            if (cell.TableCellAlign != null && !align(cell.TableCellAlign)) return;
            const offset = cellOffset(cell);
            if (offset < 0) return;
            const h = Number(cell.Properties?.rowspan ?? 1);
            const w = Number(cell.Properties?.colspan ?? 1);
            const hidden = cell.Properties?.class === "fn__none";
            if (hidden !== !!slots[r * width + c] || r + h > rows.length || c + w > width || !r && h > 1) return;
            if (hidden) {
                if (w !== 1 || h !== 1 || (cell.Children?.length ?? 0) !== offset || cell.TableCellRich) return;
                continue;
            }
            if (cell.TableCellRich) rich = true;
            const span = {r, c, h, w, cell};
            for (let y = r; y < r + h; y++) {
                for (let x = c; x < c + w; x++) {
                    if (slots[y * width + x]) return;
                    slots[y * width + x] = span;
                }
            }
        }
    }
    if (rich !== (block.Properties?.["custom-sy-table-rich"] === "1")) return;
    return {rows, width, slots, rich};
}
