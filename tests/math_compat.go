//go:build ignore

// Built offline by math_compat.py against SiYuan's pinned Lute and Go kernel.
package main

import (
	"encoding/json"
	"fmt"
	"os"

	"github.com/88250/lute/ast"
	"github.com/88250/lute/parse"
	"github.com/88250/lute/render"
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

const markdown = `普通文字 A < B & C > 0，***粗斜体 A < B & C > D "原文"***，行内公式 $0 < x < 1 \quad y > 0 \quad \text{A \& B}$。

$$
\begin{pmatrix}
a & \frac{b}{c} \\
x < y & z > 0
\end{pmatrix}
$$
`

func fixture(kind string) *parse.Tree {
	offset := 0
	dom, body := engine.Md2BlockDOMTree(markdown, true)
	switch kind {
	case "editor":
		body = engine.BlockDOM2Tree(dom)
	case "import":
		offset = 3
	default:
		check(fmt.Errorf("unknown fixture %q", kind))
	}
	doc := treenode.NewTree("20261025000000-box0001", fmt.Sprintf("/20261025000000-math%03d.sy", offset+1), "/数学样本", "数学样本")
	doc.Root.FirstChild.Unlink()
	for index := 1; body.Root.FirstChild != nil; {
		node := body.Root.FirstChild
		node.Unlink()
		if node.Type == ast.NodeKramdownBlockIAL {
			continue
		}
		node.ID = fmt.Sprintf("202610250000%02d-math%03d", index, offset+index+1)
		node.SetIALAttr("id", node.ID)
		node.SetIALAttr("updated", node.ID[:14])
		doc.Root.AppendChild(node)
		index++
	}
	treenode.UpgradeSpec(doc)
	return doc
}

func serialize(tree *parse.Tree) []byte {
	return render.NewJSONRenderer(tree, engine.RenderOptions, engine.ParseOptions).Render()
}

// Protyle stores both math forms in data-content. Its editor write path
// parses that DOM again, unlike the separate HTML export renderer.
func inspect(tree *parse.Tree) map[string]any {
	read := json.RawMessage(serialize(tree))
	dom := engine.Tree2BlockDOM(tree, engine.RenderOptions, engine.ParseOptions)
	html := render.NewHtmlRenderer(tree, engine.RenderOptions, engine.ParseOptions).Render()
	reopened := engine.BlockDOM2Tree(dom)
	return map[string]any{
		"read": read, "dom": dom, "html": string(html),
		"reopened": json.RawMessage(serialize(reopened)),
	}
}

func main() {
	out := json.NewEncoder(os.Stdout)
	out.SetEscapeHTML(false)
	if len(os.Args) == 3 && os.Args[1] == "generate" {
		data := serialize(fixture(os.Args[2]))
		check(treenode.CheckSpecJSON(data))
		var tree any
		check(json.Unmarshal(data, &tree))
		out.SetIndent("", "  ")
		check(out.Encode(tree))
		return
	}
	if len(os.Args) != 2 {
		check(fmt.Errorf("usage: math-compat FILE.sy | generate editor|import"))
	}
	data, err := os.ReadFile(os.Args[1])
	check(err)
	history, err := treenode.ParseJSONWithoutFix(data, engine.ParseOptions)
	check(err)
	active, fixed, err := treenode.ParseJSON(data, engine.ParseOptions)
	check(err)
	if fixed {
		check(fmt.Errorf("SiYuan had to repair %s", os.Args[1]))
	}
	check(out.Encode([]any{inspect(history), inspect(active)}))
}
