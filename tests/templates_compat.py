"""Compare only known, pure expressions and disposable daily notes with SiYuan."""
import argparse
import json
from pathlib import Path
import shutil
import subprocess
import sys
import tempfile

sys.dont_write_bytecode = True
from api_native import BOX, ROOT, kernel_api
from notebook_compat import api, files, ready

PATH = '/日记/{{now | date "2006/01"}}/{{now | date "2006-01-02"}} W{{ISOWeek now}}周{{WeekdayCN now}}'
BODY = """## .action{.title}

.action{if or (eq (Weekday now) 0) (eq (Weekday now) 6)}休息日.action{else}工作日.action{end}

.action{.hPath}

.action{.id} .action{.rootID} .action{.parentID}

计数 .action{(statBlock .id).RuneCount} .action{(statBlock .id).WordCount} .action{getHPathByID .id}

.action{now | dateModify "-24h" | htmlDate} 至 .action{now | dateModify "24h" | htmlDate}

.action{range $i, $v := list "晨读" "散步"}- [ ] .action{add1 $i} .action{$v}
.action{end}"""

# Each template is written twice with the native delimiter for the operation:
# {{...}} for /api/template/renderSprig and .action{...} for Markdown files.
CASES = [
    '{{$d := parseTime "2024-01-31"}}{{printf "%02d" $d.Month}} {{if eq $d.Weekday 3}}周三{{end}}',
    '{{parseTime "2024-01-31" | dateModify "1.5h" | date "2006.01.02 15:04:05"}}',
    '{{$d := parseTime "2024-01-31"}}{{(($d).AddDate 0 1 0).Format "2006-01-02"}}',
    '{{$d := parseTime "2024-01-31"}}{{div ($d.Sub (toDate "2006-01-02" "2024-01-15")).Hours 24}}',
    '{{$d := parseTime "2024-01-31"}}{{div ((toDate "2006-01-02" "2024-02-15").Sub $d).Hours 24}}',
    '{{$d := parseTime "2024-01-31"}}{{if $d.Before ($d.AddDate 1 0 0)}}{{$d.Format "2006-01-02"}}{{end}}',
    '{{ $v := " 春季计划 " | trim }}{{if hasPrefix "春" $v}}春天{{else}}其他{{end}} {{quote $v}}',
    '{{ $d := parseTime "2021-01-03" }}{{ISOYear $d}}-W{{ISOWeek $d}} {{ISOMonth $d}} {{WeekdayCN2 $d}}',
    '{{ $d := toDate "2006-01-02" "2024-02-29" }}{{htmlDate (ISOWeekDate 1 $d)}} {{date "Monday January 2" $d}}',
    '{{ $d := mustToDate "2006/01/02" "2026/10/31" }}{{ $d | dateModify "26h3m4s" | date "2006年01月02日 15:04:05" }}',
    '{{if false}}X{{else if and (lt 2 3) (eq 2 1 2)}}Y{{else}}Z{{end}}',
    '{{ $n := 0 }}{{range $i,$item := until 4}}{{$n = add $n $item}}{{printf "%02d=%d " $i $n}}{{end}}',
    '{{range untilStep 4 0 -1}}{{.}}{{end}} {{range list}}{{.}}{{else}}空{{end}}',
    '{{with "中文 abc!"}}{{len .}} {{runeCount .}} {{wordCount .}}{{end}}',
    '{{list "x" "y" | join "/"}} {{index (splitList "-" "ab-cd") 1}} {{countif (list 1 2 3) "gt" 1}}',
    '{{"a|b" | replace "|" " " | upper}} {{cat (repeat 3 "x") (pow 2 4)}}',
    '{{printf "%s:%03d%%" "进度" (mul 7 11)}} {{mod 7 3}} {{max 9 0 10}}',
    'a {{- /* comment */ -}} b {{default "none" ""}} {{ternary "yes" "no" (contains "a" "ab")}}',
    '{{$d := parseTime "2024-02-29"}}{{$d.Year}} {{$d.Month}} {{$d.Day}} {{$d.Weekday}} {{$d.YearDay}}',
]


def seed(data):
    meta = data / BOX / ".siyuan"
    meta.mkdir(parents=True)
    (meta / "conf.json").write_text(json.dumps({
        "name": "模板联测", "closed": False, "encrypted": False,
        "dailyNoteSavePath": PATH, "dailyNoteTemplatePath": "/日记/每天.md",
    }, ensure_ascii=False), encoding="utf-8")
    templates = data / "templates"
    (templates / "日记").mkdir(parents=True)
    (templates / "日记/每天.md").write_text(BODY, encoding="utf-8")
    for i, source in enumerate(CASES):
        (templates / f"case-{i}.md").write_text(
            source.replace("{{", ".action{").replace("}}", "}"), encoding="utf-8")


def inspect(base, data, samples, reopened):
    ready(base, BOX)
    result = []
    for sample in samples:
        day = sample["date"]
        query = dict(notebook=BOX, date=day)
        plan = api(base, "filetree/getDailyNoteInfo", **query)
        expected = sample["after" if reopened else "before"]
        assert expected["code"] == 0 and plan == expected["data"], (day, plan, expected)
        created = api(base, "filetree/createDailyNote", app="template-test", **query)
        api(base, "sqlite/flushTransaction")
        info = api(base, "filetree/getDailyNoteInfo", **query)
        assert info["existed"] and info["id"] == created["id"] and info["title"] == plan["title"], info
        assert info["hPath"] == plan["hPath"]
        assert api(base, "filetree/createDailyNote", app="template-test", **query) == created
        path, = (data / BOX).rglob(created["id"] + ".sy")
        doc = json.loads(path.read_bytes())
        stamp = day.replace("-", "")
        assert doc["Properties"]["custom-dailynote-" + stamp] == stamp
        blocks = doc["Children"]
        texts = ["".join(child.get("Data", "") for child in b.get("Children", [])) for b in blocks]
        assert texts[3] == f'{doc["ID"]} {doc["ID"]} {path.parent.name}', (texts, doc)
        texts[3] = "<root> <root> <parent>"
        assert texts[0] == info["title"] and texts[2] == info["hPath"], texts
        assert blocks[-1]["Type"] == "NodeList" and len(blocks[-1]["Children"]) == 2
        # Verify the kernel parses the generated list, not only its JSON shape.
        md = api(base, "block/getBlockKramdown", id=blocks[-1]["ID"])["kramdown"]
        assert "1 晨读" in md and "2 散步" in md, md
        result.append((texts, [b["Type"] for b in blocks]))
    return result


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--app", type=Path, default=ROOT.parent / "siyuanVIP/app")
    parser.add_argument("--kernel", type=Path, default=ROOT.parent / ".siyuan-dev/SiYuan-Kernel")
    args = parser.parse_args()
    with tempfile.TemporaryDirectory() as tmp:
        root = Path(tmp)
        source = root / "fixture"
        seed(source)
        initial = files(source)
        rust = json.loads(subprocess.check_output([
            "cargo", "run", "--locked", "--offline", "--no-default-features",
            "--example", "templates_interop", "--", source, root], cwd=ROOT))
        assert files(root / "snapshot") == initial == files(source)
        results = []
        for name, directory in [("original", source), ("reopen", root / "current")]:
            folder = root / name
            data = folder / "workspace/data"
            shutil.copytree(directory, data)
            with kernel_api(folder, args.app.resolve(), args.kernel.resolve()) as base:
                if name == "original":
                    for i, case in enumerate(CASES):
                        original = api(base, "template/renderSprig", template=case)
                        local = rust["expressions"][f"templates/case-{i}.md"]
                        assert original == local, (case, original, local)
                    print(f"Matched {len(CASES)} expression templates", flush=True)
                results.append(inspect(base, data, rust["days"], name == "reopen"))
        assert results[0] == results[1], results
        assert files(source) == initial
        print("Matched native daily plans, headings, date math, context fields, tasks and repeated opens")


if __name__ == "__main__":
    main()
