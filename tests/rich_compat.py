"""Read .sy exports with SiYuan's Go kernel and compare stored rich projections.

Without arguments, regenerate and verify both fixtures in a temporary directory.
Pass --against-fixtures FILE.sy ... after editing their ordinary body in Rust.
For arbitrary changes to the rich source, omit --against-fixtures.
Pass --edited-title FILE.sy to check the second export of examples/rich_interop.rs.
"""

import argparse
import json
import os
from pathlib import Path
import subprocess
import tempfile

HERE = Path(__file__).resolve().parent
WORKSPACE = HERE.parents[1]


def build_go(directory, kernel, toolchain):
    # Use the actual local kernel packages. Offline, no manifest updates, no git.
    go = "go"
    env = dict(os.environ, GOENV="off", GOFLAGS="", GOWORK="off", GOPROXY="off",
               GOSUMDB="off", GOTOOLCHAIN="local", GONOPROXY="none")
    if toolchain:
        go = toolchain / "go/bin/go"
        env.update(GOROOT=str(toolchain / "go"), GOPATH=str(toolchain / "gopath"),
                   GOMODCACHE=str(toolchain / "gopath/pkg/mod"),
                   GOCACHE=str(toolchain / "go-cache"))
    helper = directory / "rich-compat"
    subprocess.run([go, "build", "-buildvcs=false", "-mod=readonly", "-o", helper,
                    HERE / "rich_compat.go"], cwd=kernel, env=env, check=True)
    return helper


def rich_fields(root):
    """Include encoded source strings verbatim, even the nested inline AST JSON."""
    fields = {"Spec": root.get("Spec")}
    if "DocumentTitle" in root:
        props = root["Properties"]
        fields.update(DocumentTitle=root["DocumentTitle"], title=props["title"],
                      empty=props.get("custom-sy-title-empty"))
    cells = []

    def visit(node, marked=False):
        if node.get("Type") == "NodeTable":
            marked = node.get("Properties", {}).get("custom-sy-table-rich") == "1"
        if "TableCellRich" in node:
            cells.append((marked, node["TableCellRich"], node.get("Children", [])))
        for child in node.get("Children", []):
            visit(child, marked)

    visit(root)
    if cells:
        fields["cells"] = cells
    return fields


def verify(helper, path):
    raw = json.loads(path.read_bytes())
    expected = rich_fields(raw)
    if not ("DocumentTitle" in expected or "cells" in expected):
        raise ValueError(f"{path}: no rich source found")
    outputs = json.loads(subprocess.check_output([helper, path.resolve()], cwd=helper.parent))
    for reader, output in zip(("history", "active"), outputs, strict=True):
        for stage in ("read", "refreshed"):
            actual = rich_fields(output.pop(stage))
            if expected != actual:
                changed = sorted(k for k in expected.keys() | actual.keys()
                                 if expected.get(k) != actual.get(k))
                raise ValueError(f"{path}: {reader}/{stage} changed {changed}")
    history, active = outputs
    if history != active:
        raise ValueError(f"{path}: history and active HTML/text differ")
    if "DocumentTitle" in expected and not active.get("titleHTML"):
        raise ValueError(f"{path}: missing title rendering")
    if len(active["cellHTML"] or []) != len(expected.get("cells", [])):
        raise ValueError(f"{path}: missing cell rendering")
    return expected, active


def fixtures(helper, destination):
    references = []
    for kind in ("title", "table"):
        name = f"rich-{kind}.sy"
        generated = subprocess.check_output([helper, "generate", kind], cwd=helper.parent)
        path = helper.parent / name
        path.write_bytes(generated)
        fields, view = verify(helper, path)
        if kind == "title":
            if (view["title"] != "计划 A/B & 预算x+y注正文" or
                    'data-type="strong em"' not in view["titleHTML"] or
                    "仅备注可见" not in view["titleHTML"]):
                raise ValueError(f"{name}: unexpected title or rendering")
        elif not all(tag in view["cellHTML"][0] for tag in
                     ("<ul", "第一项", "<blockquote", 'class="language-go"', "x^2")):
            raise ValueError(f"{name}: unexpected Kramdown rendering")
        if destination:
            destination.mkdir(parents=True, exist_ok=True)
            (destination / name).write_bytes(generated)
        elif (HERE / "fixtures" / name).read_bytes() != generated:
            raise ValueError(f"{name}: saved fixture differs from Go output")
        references.append((fields, view))
        print(f"SiYuan generated and reopened {name} (Spec {fields['Spec']})")
    return references


def check_edited_title(path, view):
    # Compare semantic output from Go, independent of the Rust title projection.
    expected = '计划 A/B & 结算 <A> & "B" 🌱x+y注正文 / 完成'
    fragments = (
        '<span data-type="mark u">结算 &lt;A&gt; &amp; &quot;B&quot; 🌱</span>',
        'data-type="inline-math" data-subtype="math" data-content="x+y"',
        '注<sup>（仅备注可见）</sup>',
        'data-type="block-ref" data-subtype="s" data-id="20261025000001-title02">正文</span>',
    )
    if view.get("title") != expected or not all(part in view["titleHTML"] for part in fragments):
        raise ValueError(f"{path}: unexpected SiYuan edited title or HTML")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("files", nargs="*", type=Path)
    mode = parser.add_mutually_exclusive_group()
    mode.add_argument("--against-fixtures", action="store_true")
    mode.add_argument("--edited-title", action="store_true",
                      help="verify the edited title from examples/rich_interop.rs")
    parser.add_argument("--generate", type=Path, metavar="DIR", help="write both fixtures to DIR")
    parser.add_argument("--kernel", type=Path, default=WORKSPACE / "siyuanVIP/kernel")
    default = WORKSPACE / ".siyuan-dev"
    parser.add_argument("--toolchain", type=Path, default=default if default.is_dir() else None,
                        help="local directory containing go/, go-cache/ and gopath/")
    args = parser.parse_args()
    if (args.edited_title or args.against_fixtures) and not args.files:
        parser.error("expected at least one exported .sy file")
    if args.generate and args.files:
        parser.error("--generate takes no input files")
    with tempfile.TemporaryDirectory(prefix="obobsang-rich-") as tmp:
        helper = build_go(Path(tmp), args.kernel, args.toolchain.resolve() if args.toolchain else None)
        if not args.files or args.against_fixtures:
            references = fixtures(helper, args.generate)
        for path in args.files:
            result = verify(helper, path)
            if args.against_fixtures and result not in references:
                raise ValueError(f"{path}: rich source, projection or rendering differs from fixture")
            if args.edited_title:
                check_edited_title(path, result[1])
            print(f"SiYuan reopened {path} (Spec {result[0]['Spec']})")


if __name__ == "__main__":
    main()
