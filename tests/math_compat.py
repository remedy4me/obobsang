"""Verify original SiYuan formula fixtures or exports from examples/math_interop.rs.

No arguments regenerates both samples offline in a temporary directory.
Supply --stage formatted or --stage edited with the corresponding .sy exports.
Requires the original kernel, cached Go modules and Node for the bundled KaTeX.
"""

import argparse
from html import unescape
from html.parser import HTMLParser
import json
import os
from pathlib import Path
import subprocess
import tempfile

HERE = Path(__file__).resolve().parent
WORKSPACE = HERE.parents[1]


def build_go(directory, kernel, toolchain):
    # Match rich_compat.py. Compile against the kernel without changing go.mod.
    go = "go"
    env = dict(os.environ, GOENV="off", GOFLAGS="", GOWORK="off", GOPROXY="off",
               GOSUMDB="off", GOTOOLCHAIN="local", GONOPROXY="none")
    if toolchain:
        go = toolchain / "go/bin/go"
        env.update(GOROOT=str(toolchain / "go"), GOPATH=str(toolchain / "gopath"),
                   GOMODCACHE=str(toolchain / "gopath/pkg/mod"),
                   GOCACHE=str(toolchain / "go-cache"))
    helper = directory / "math-compat"
    subprocess.run([go, "build", "-buildvcs=false", "-mod=readonly", "-o", helper,
                    HERE / "math_compat.go"], cwd=kernel, env=env, check=True)
    return helper


def expected(stage):
    plain = "普通文字 A < B & C > 0，"
    styled = '粗斜体 A < B & C > D "原文"'
    if stage == "original":
        content = [("", plain), ("em strong", styled), ("", "，行内公式 ")]
    else:
        content = [("u", plain), ("em strong u", styled), ("u", "，"), ("", "行内公式 ")]
    if stage == "edited":
        return content + [
            ("inline-math", r'0 < t < 2 \quad y > x \quad \text{"A" \& B}'),
            ("", "。🌱"), ("inline-math", "x < y"), ("", "。"),
            ("inline-math", r"\frac{a}{b}"),
            ("display", r"""\begin{aligned}
x &< \frac{1}{2} \\
y &> 0
\end{aligned}"""),
            ("display", r"\begin{bmatrix}1 & 2 \\ 3 & 4\end{bmatrix}"),
        ]
    return content + [
        ("inline-math", r"0 < x < 1 \quad y > 0 \quad \text{A \& B}"),
        ("", "。"),
        ("display", r"""\begin{pmatrix}
a & \frac{b}{c} \\
x < y & z > 0
\end{pmatrix}"""),
    ]


def styles(kinds):
    return " ".join(sorted(kinds.split()))


def ast_content(root):
    paragraph, *blocks = root["Children"]
    if paragraph["Type"] != "NodeParagraph":
        raise ValueError("first block should be a paragraph")
    parts = []
    for leaf in paragraph["Children"]:
        if leaf["Type"] == "NodeText":
            parts.append(("", leaf["Data"]))
        elif leaf["Type"] == "NodeTextMark":
            mark = styles(leaf["TextMarkType"])
            key = "TextMarkInlineMathContent" if mark == "inline-math" else "TextMarkTextContent"
            parts.append((mark, unescape(leaf[key])))
        else:
            raise ValueError(f"unexpected leaf {leaf['Type']}")
    for block in blocks:
        if block["Type"] != "NodeMathBlock" or [n["Type"] for n in block["Children"]] != [
            "NodeMathBlockOpenMarker", "NodeMathBlockContent", "NodeMathBlockCloseMarker"
        ]:
            raise ValueError("incorrect display math markers")
        parts.append(("display", block["Children"][1]["Data"]))
    return parts


class Rendered(HTMLParser):
    """Read the original editor's data-content and the separate HTML export."""

    def __init__(self, source):
        super().__init__()
        self.parts = []
        self.paragraph = False
        self.display = False
        self.mark = ""
        self.feed(source)
        self.close()

    def handle_starttag(self, tag, attrs):
        attrs = dict(attrs)
        if tag == "p" or attrs.get("contenteditable") == "true":
            self.paragraph = True
        if tag == "span":
            self.mark = styles(attrs["data-type"])
        if attrs.get("data-subtype") == "math":
            self.parts.append((self.mark if tag == "span" else "display", attrs["data-content"]))
        self.display = attrs.get("class") == "language-math"

    def handle_endtag(self, tag):
        if tag == "span":
            self.mark = ""
        if tag in ("p", "div"):
            self.paragraph = self.display = False

    def handle_data(self, data):
        if self.paragraph:
            self.parts.append((self.mark, data))
        elif self.display:
            self.parts.append(("display", data))


KATEX = """
const katex = require(process.argv[1]);
for (const [kind, source] of JSON.parse(require('fs').readFileSync(0, 'utf8'))) {
    const html = katex.renderToString(source, {
        displayMode: kind === 'display', throwOnError: true, trust: false,
    });
    if (!html.includes('katex-mathml') || !html.includes('katex-html')) {
        throw new Error('KaTeX returned an incomplete formula');
    }
}
"""


def verify(helper, katex, path, stage):
    raw = json.loads(path.read_bytes())
    history, active = json.loads(subprocess.check_output([helper, path.resolve()], cwd=helper.parent))
    # Go can enumerate attributes such as updated/id in either order.
    # Compare the rendered text and data-content in document order instead.
    for reader, result in (("history", history), ("current", active)):
        if raw["Children"] != result["read"]["Children"]:
            raise ValueError(f"{path}: {reader} changed the stored source")
        # Unlike inline math, block math does not change escape conventions.
        # An accidental identity on NodeMathBlockContent disappears on save.
        if raw["Children"][1:] != result["reopened"]["Children"][1:]:
            raise ValueError(f"{path}: {reader} editor save changed a display math block")
        dom = Rendered(result["dom"]).parts
        for step, actual in [("Go AST", ast_content(result["read"])),
                             ("editor DOM", dom),
                             ("HTML", Rendered(result["html"]).parts),
                             ("editor save", ast_content(result["reopened"]))]:
            if actual != expected(stage):
                raise ValueError(f"{path}: {reader}/{step} differs from {stage} text/marks/math: {actual}")
    formulas = [part for part in dom if part[0] in ("inline-math", "display")]
    subprocess.run(["node", "-e", KATEX, katex], cwd=helper.parent, check=True,
                   input=json.dumps(formulas).encode())
    print(f"{path.name} ({stage}) passed both Go readers, DOM, HTML and {len(formulas)} KaTeX renders")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("files", type=Path, nargs="*")
    parser.add_argument("--stage", choices=("original", "formatted", "edited"), default="original")
    parser.add_argument("--generate", type=Path, metavar="DIR")
    parser.add_argument("--kernel", type=Path, default=WORKSPACE / "siyuanVIP/kernel")
    default = WORKSPACE / ".siyuan-dev"
    parser.add_argument("--toolchain", type=Path, default=default if default.is_dir() else None)
    args = parser.parse_args()
    if args.generate and args.files:
        parser.error("--generate takes no input files")
    if not args.files and args.stage != "original":
        parser.error("supply the matching .sy exports")
    with tempfile.TemporaryDirectory(prefix="obobsang-math-") as tmp:
        kernel = args.kernel.resolve()
        helper = build_go(Path(tmp), kernel, args.toolchain.resolve() if args.toolchain else None)
        katex = kernel.parent / "app/stage/protyle/js/katex/katex.min.js"
        if args.files:
            for path in args.files:
                verify(helper, katex, path, args.stage)
            return
        for kind in ("editor", "import"):
            path = Path(tmp) / f"math-{kind}.sy"
            generated = subprocess.check_output([helper, "generate", kind], cwd=tmp)
            path.write_bytes(generated)
            verify(helper, katex, path, "original")
            if args.generate:
                args.generate.mkdir(parents=True, exist_ok=True)
                (args.generate / path.name).write_bytes(generated)
            elif generated != (HERE / "fixtures" / path.name).read_bytes():
                raise ValueError(f"{path.name}: saved fixture differs from Go output")


if __name__ == "__main__":
    main()
