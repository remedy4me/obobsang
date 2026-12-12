"""Compare bundled themes with the original SDK and appearance settings, offline."""
import json
import os
from pathlib import Path
import re
import subprocess
import sys
import tempfile
from zipfile import ZipFile, ZIP_DEFLATED

HERE = Path(__file__).resolve().parent
BASE = HERE.parents[1]
SIYUAN = BASE / "siyuanVIP"


def compare(binary, tmp):
    tools = BASE / ".siyuan-dev"
    env = dict(os.environ, GOENV="off", GOFLAGS="", GOWORK="off", GOPROXY="off", GOSUMDB="off",
               GOTOOLCHAIN="local", GONOPROXY="none", GOROOT=str(tools/"go"), GOPATH=str(tools/"gopath"),
               GOMODCACHE=str(tools/"gopath/pkg/mod"), GOCACHE=str(tools/"go-cache"))
    helper = tmp / "themes-go"
    subprocess.run([tools/"go/bin/go", "build", "-p=2", "-buildvcs=false", "-mod=readonly", "-o", helper,
                    HERE/"themes_native.go"], env=env, cwd=SIYUAN/"kernel", check=True)
    args = []
    for name in ("daylight", "midnight"):
        root = SIYUAN/"app/appearance/themes"/name
        path = tmp/(name+".zip")
        with ZipFile(path, "w", compression=ZIP_DEFLATED) as z:
            for f in ("theme.css", "theme.json"):
                z.write(root/f, "包/"+f)
        args.extend([root, path])

    def run(program):
        return [json.loads(line) for line in subprocess.check_output([program, *args], cwd=tmp).splitlines()]

    settings, *expected = run(helper)
    result = run(binary)
    for path, (name, version, modes), item in zip(args, expected, result, strict=True):
        assert item["name"] == name and item["version"] == version
        assert [k for k in ("light", "dark") if item[k]] == modes
        css = (SIYUAN/"app/appearance/themes"/name/"theme.css").read_text()
        colors = item[modes[0]]
        for key, native in {"accent": "theme-primary", "paper": "theme-background",
                            "side": "theme-surface", "ink": "theme-on-background",
                            "muted": "theme-on-surface", "reference": "protyle-inline-blockref-color",
                            "link": "protyle-inline-link-color", "file": "protyle-inline-fileref-color"}.items():
            alias = re.search(r"--b3-"+native+r":\s*var\(--b3-([a-z-]+)\);",css)
            if alias:
                native = alias[1]
            value = re.search(r"--b3-"+native+r":\s*#([A-Fa-f0-9]+);",css)[1].lower()
            if len(value) == 3:
                value = "".join(c*2 for c in value)
            assert colors[key] == "#"+value, (path,key,colors[key],value)
    assert result[0] == result[1] and result[2] == result[3]
    themes = {}
    for name in ("github", "base16/dracula", "github-dark", "atom-one-light", "atom-one-dark"):
        css = (SIYUAN/"app/stage/protyle/js/highlight.js/styles"/(name+".min.css")).read_text()
        themes[name] = re.search(r"\.code-block\{color:(#\w+);background:(#\w+)",css).groups()
    subprocess.run(["node", HERE/"themes_ui.mjs", "--native"],check=True,cwd=tmp,
                   input=json.dumps(dict(settings=settings,themes=themes,results=result)).encode())
    print("Original Go appearance settings, two directories, wrapped theme archives and five code themes agree.")


if __name__ == "__main__":
    with tempfile.TemporaryDirectory(prefix="native-themes-") as tmp:
        compare(Path(sys.argv[1]).resolve(strict=True), Path(tmp))
