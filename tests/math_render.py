"""Check the compiled offline math worker against SiYuan's bundled guide.

Run from the project root with the executable and the original app/guide path.
This exercises conversion and the JSON protocol, not WebView font rendering.
Unsupported commands, invalid syntax and excessive expressions return null so
the reader can keep the original source. No TeX executable or network is used.
"""

import argparse
from collections import Counter
from concurrent.futures import ThreadPoolExecutor
from html import unescape
import json
import os
from pathlib import Path
import subprocess
import tempfile
import xml.etree.ElementTree as ET


FIXTURES = Path(__file__).resolve().parent / "fixtures"
NS = "{http://www.w3.org/1998/Math/MathML}"
FLAG = "--obobsang-math-worker"


def formulas(path):
    root = json.loads(path.read_text(encoding="utf-8-sig"))
    todo = [root]
    if "DocumentTitle" in root:
        todo.extend(reversed(json.loads(root["DocumentTitle"]["content"])))
    while todo:
        node = todo.pop()
        children = node.get("Children", [])
        if node["Type"] == "NodeMathBlock":
            item, = [child for child in children if child["Type"] == "NodeMathBlockContent"]
            yield {"source": item["Data"], "display": True}
        elif node["Type"] == "NodeTextMark" and "inline-math" in node.get("TextMarkType", "").split():
            yield {"source": unescape(node["TextMarkInlineMathContent"]), "display": False}
        todo.extend(reversed(children))


def invoke(binary, items, *, reject=False):
    # Isolate the profile even if an older executable is accidentally supplied.
    with tempfile.TemporaryDirectory() as profile:
        env = dict(os.environ, OBOBSANG_PROFILE=profile)
        result = subprocess.run(
            [binary, FLAG], env=env, capture_output=True, timeout=15,
            input=json.dumps(items, ensure_ascii=False).encode("utf-8"),
        )
    if reject:
        assert result.returncode == 1 and not result.stdout, "invalid batch was not rejected"
        return
    result.check_returncode()
    output = json.loads(result.stdout)
    assert isinstance(output, list) and len(items) == len(output), "worker response length mismatch"
    for item, xml in zip(items, output):
        if xml is None:
            continue
        assert isinstance(xml, str) and len(xml.encode()) <= 256 * 1024
        assert "<!" not in xml and "<?" not in xml
        math = ET.fromstring(xml)
        assert math.tag == NS + "math" and len(math), "expected namespaced MathML content"
        assert math.get("display", "inline") == ("block" if item["display"] else "inline")
        for node in math.iter():
            assert node.tag.startswith(NS) and node.tag[len(NS):].startswith("m"), node.tag
            assert not any(k.startswith("on") or k.endswith(("href", "src")) for k in node.attrib)
    return output


def check_guide(binary, guide):
    paths = sorted(guide.rglob("*.sy"))
    assert len(paths) == 434, f"expected 434 guide documents, found {len(paths)}"
    items = [item for path in paths for item in formulas(path)]
    assert Counter(row["display"] for row in items) == {False: 10, True: 10}
    unique = {(row["source"], row["display"]) for row in items}
    assert len(unique) == 3
    output = invoke(binary, items)
    fallback = Counter(item["source"] for item, xml in zip(items, output) if xml is None)
    print(f"guide: {len(paths)} documents, 10 inline + 10 display, {len(unique)} unique, "
          f"MathML {len(items) - fallback.total()}/{len(items)}")
    for source, count in fallback.items():
        print(f"  source fallback x{count}: {source!r}")
    assert not fallback, "a guide formula did not produce MathML"
    for item, xml in zip(items, output):
        assert ("<mfrac" if r"\frac" in item["source"] else "<msup") in xml


def check_samples(binary):
    # SiYuan's editor writes literal operators; the importer escapes inline ones.
    samples = [list(formulas(FIXTURES / f"math-{kind}.sy")) for kind in ("editor", "import")]
    assert samples[0] == samples[1] and [row["display"] for row in samples[0]] == [False, True]
    with ThreadPoolExecutor(max_workers=2) as pool:
        a, b = pool.map(lambda items: invoke(binary, items), samples)
    assert a == b and all(a), "editor/import conversion differed"
    inline, matrix = a
    assert "<" in "".join(ET.fromstring(inline).itertext()) and "&amp;" in inline
    assert "<mtable" in matrix and "<mfrac" in matrix and "&lt;" in matrix
    print("fixtures: 4/4 MathML, 2 concurrent workers, escaped and literal inputs agree")


def check_rejections(binary):
    good = {"source": "x^2", "display": False}
    bad = [" ", r"\frac{", r"\unknowncommand{x}", r"\href{https://example.invalid}{x}",
           r"\newcommand{\x}{y}", "{" * 49 + "x" + "}" * 49, "中" * 10923]
    items = [good, *({"source": text, "display": True} for text in bad), good]
    output = invoke(binary, items)
    assert output[0] == output[-1] and output[0] and output[1:-1] == [None] * len(bad)
    invoke(binary, [good] * 33, reject=True)
    invoke(binary, [{"source": "x" * 65537, "display": False}], reject=True)
    print("fallback: blank, malformed, unknown, links, macros, nesting and UTF-8 size limits; "
          "batch limits enforced")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("binary", type=Path)
    parser.add_argument("guide", type=Path)
    args = parser.parse_args()
    binary = args.binary.resolve(strict=True)
    check_guide(binary, args.guide)
    check_samples(binary)
    check_rejections(binary)


if __name__ == "__main__":
    main()
