//go:build ignore

// Built offline by rich_compat.py against the original kernel and its pinned Lute.
package main

import (
	"encoding/json"
	"fmt"
	"os"

	"github.com/88250/lute/ast"
	"github.com/88250/lute/parse"
	"github.com/88250/lute/render"
	"github.com/siyuan-note/siyuan/kernel/av"
	"github.com/siyuan-note/siyuan/kernel/treenode"
	"github.com/siyuan-note/siyuan/kernel/util"
)

var engine = util.NewLute()

func check(err error) {
	if err != nil {
		fmt.Fprintln(os.Stderr, err)
		os.Exit(1)
	}
}

func setID(n *ast.Node, id string) {
	n.ID = id
	n.SetIALAttr("id", id)
	n.SetIALAttr("updated", id[:14])
}

func fixture(kind string) *parse.Tree {
	tree := treenode.NewTree("20261025000000-box0001", "/20261025000000-"+kind+"01.sy", "/示例", "示例")
	body := tree.Root.FirstChild
	setID(body, "20261025000001-"+kind+"02")
	body.AppendChild(&ast.Node{Type: ast.NodeText, Tokens: []byte("可编辑的正文")})
	switch kind {
	case "title":
		p := &ast.Node{Type: ast.NodeParagraph}
		p.AppendChild(&ast.Node{Type: ast.NodeText, Tokens: []byte("计划 A/B & ")})
		p.AppendChild(&ast.Node{Type: ast.NodeTextMark, TextMarkType: "strong em", TextMarkTextContent: "预算"})
		p.AppendChild(&ast.Node{Type: ast.NodeTextMark, TextMarkType: "inline-math", TextMarkInlineMathContent: "x+y"})
		p.AppendChild(&ast.Node{Type: ast.NodeTextMark, TextMarkType: "inline-memo", TextMarkTextContent: "注", TextMarkInlineMemoContent: "仅备注可见"})
		p.AppendChild(&ast.Node{Type: ast.NodeTextMark, TextMarkType: "block-ref", TextMarkTextContent: "正文", TextMarkBlockRefID: body.ID, TextMarkBlockRefSubtype: "s"})
		check(treenode.SetDocumentTitleParagraph(tree.Root, p))
	case "table":
		table := parse.Parse("", []byte("| 项目 |\n| --- |\n| 原值 |\n"), engine.ParseOptions).Root.FirstChild
		table.Unlink()
		table.Tokens = nil
		setID(table, "20261025000002-table03")
		tree.Root.AppendChild(table)
		cell := table.LastChild.FirstChild
		cell.TableCellRich = &ast.TableCellRich{Spec: 1, Format: "kramdown", Content: "- **第一项**\n- 第二项\n\n> 引用\n\n```go\na | b\nc\n```\n\n$$\nx^2\n$$"}
		check(treenode.RefreshTableCellRichProjection(tree.Root))
	default:
		check(fmt.Errorf("unknown fixture %q", kind))
	}
	treenode.UpgradeSpec(tree)
	return tree
}

func serialize(tree *parse.Tree) []byte {
	return render.NewJSONRenderer(tree, engine.RenderOptions, engine.ParseOptions).Render()
}

func renderHTML(fragment *parse.Tree) string {
	// The Kramdown parser assigns new block IDs even to in-memory fragments.
	// Drop these ephemeral attributes only for HTML comparison.
	ast.Walk(fragment.Root, func(node *ast.Node, entering bool) ast.WalkStatus {
		if entering && node.IsBlock() {
			node.ID = ""
			node.RemoveIALAttr("id")
			node.RemoveIALAttr("updated")
		}
		return ast.WalkContinue
	})
	return string(render.NewHtmlRenderer(fragment, engine.RenderOptions, engine.ParseOptions).Render())
}

// SiYuan refreshes cells on load and syncs them back on write. Compare both
// stages with the original bytes so stale projections cannot pass unnoticed.
func inspect(tree *parse.Tree) map[string]any {
	check(treenode.ValidateDocumentTitle(tree.Root))
	check(treenode.ValidateTableCellRich(tree.Root))
	snapshot := map[string]any{"read": json.RawMessage(serialize(tree))}
	check(treenode.RefreshTableCellRichProjection(tree.Root))
	check(treenode.SyncTableCellRichInlineChanges(tree.Root))
	snapshot["refreshed"] = json.RawMessage(serialize(tree))
	if tree.Root.DocumentTitle != nil {
		p, err := treenode.DocumentTitleParagraph(tree.Root)
		check(err)
		p.Parent = nil
		fragment := &parse.Tree{Root: &ast.Node{Type: ast.NodeDocument}}
		fragment.Root.AppendChild(p)
		snapshot["title"] = treenode.DocumentTitleText(p)
		snapshot["titleHTML"] = renderHTML(fragment)
	}
	var cells []string
	ast.Walk(tree.Root, func(n *ast.Node, entering bool) ast.WalkStatus {
		if entering && n.TableCellRich != nil {
			fragment, err := av.ParseTableCellRich(n.TableCellRich)
			check(err)
			cells = append(cells, renderHTML(fragment))
			return ast.WalkSkipChildren
		}
		return ast.WalkContinue
	})
	snapshot["cellHTML"] = cells
	return snapshot
}

func main() {
	out := json.NewEncoder(os.Stdout)
	out.SetEscapeHTML(false)
	if len(os.Args) == 3 && os.Args[1] == "generate" {
		data := serialize(fixture(os.Args[2]))
		check(treenode.CheckSpecJSON(data))
		var document map[string]any
		check(json.Unmarshal(data, &document))
		out.SetIndent("", "  ")
		check(out.Encode(document))
		return
	}
	if len(os.Args) != 2 {
		check(fmt.Errorf("usage: rich-compat FILE.sy | generate title|table"))
	}
	data, err := os.ReadFile(os.Args[1])
	check(err)
	historical, err := treenode.ParseJSONWithoutFix(data, engine.ParseOptions)
	check(err)
	active, fixed, err := treenode.ParseJSON(data, engine.ParseOptions)
	check(err)
	if fixed {
		check(fmt.Errorf("SiYuan had to repair %s", os.Args[1]))
	}
	check(out.Encode([]any{inspect(historical), inspect(active)}))
}
