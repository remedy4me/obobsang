"""Asset and template read contracts. Uses an isolated synthetic data tree only."""
import json
import os
from pathlib import Path
import subprocess
import tempfile

from api_native import (BOX, CHILD, CP, DOC, H1, MISSING, P1, P2, PATH, ROOT, SIBLING,
                        differences, kernel_api, post, query, rust_api, seed)

PNG = "assets/星 图-20261028120000-image01.png"
PDF = "assets/book-20261028120100-book001.pdf"
LOST = "assets/missing-20261028120200-file001.txt"
UNUSED = "assets/empty-20261028120300-file002.txt"
SRC = PNG.replace(" ", "%20")
RULES = ".siyuan/assets-cleanup-ignore"


def prepare(data, rules):
    seed(data)
    file = data / BOX / PATH[1:]
    doc = json.loads(file.read_bytes())
    nodes = doc["Children"][0]["Children"]
    for src in (SRC + "?x", SRC, "https://example.invalid/image.webp", SRC):
        nodes.append(dict(Type="NodeImage", Children=[
            dict(Type="NodeBang"), dict(Type="NodeOpenBracket"),
            dict(Type="NodeLinkText", Data="图片"), dict(Type="NodeCloseBracket"),
            dict(Type="NodeOpenParen"), dict(Type="NodeLinkDest", Data=src),
            dict(Type="NodeCloseParen")]))
    for link in (PDF, LOST):
        nodes.append(dict(Type="NodeTextMark", TextMarkType="a", TextMarkAHref=link,
                          TextMarkTextContent="资料"))
    nodes[1]["Properties"] = {"custom-sy-live-photo": "1", "custom-sy-live-photo-video": PDF}
    nodes.append(dict(Type="NodeTextMark", TextMarkType="file-annotation-ref",
                      TextMarkFileAnnotationRefID=PDF + "/20261027110000-attr001",
                      TextMarkTextContent="anno"))
    doc["Children"].append(dict(ID="20261027110000-stage01", Type="NodeHTMLBlock",
                                Data=f'<img src="{SRC}"><audio src="{PDF}"></audio>'))
    doc["Properties"]["title-img"] = f"background-image: url({PDF});"
    file.write_text(json.dumps(doc, ensure_ascii=False))
    (data / "assets").mkdir()
    (data / PNG).write_bytes(bytes.fromhex(
        "89504e470d0a1a0a0000000d4948445200000001000000010804000000b51c0c02"
        "0000000b4944415478da6364f80f00010501012718e3660000000049454e44ae426082"))
    (data / PDF).write_bytes(b"synthetic")
    (data / (PDF + ".sya")).write_text('{"foo":"bar"}')
    (data / UNUSED).write_bytes(b"x" * 1040)
    (data / "templates/Plans").mkdir(parents=True)
    (data / "templates/我的 日报.md").write_text("{{now}}")
    (data / "templates/Plans/notes.md").write_text("safe")
    (data / "assets/ocr-texts.json").write_text(json.dumps({PNG: "星际远航"}))
    if rules:
        (data / ".siyuan").mkdir()
        (data / RULES).write_text("# ignored\n*.txt\n")


def cases():
    for path in ("asset/getDocAssets", "asset/getDocImageAssets", "asset/getDocPreviewImages",
                 "template/getDocSaveAsTemplateInfo"):
        for key in (DOC, P1, P2, CHILD, CP, SIBLING, H1, MISSING, "bad"):
            yield path, dict(id=key)
    for retain in (True, False, "x"):
        yield "asset/getDocAssets", dict(id=DOC, retainQueryStr=retain)
    yield "asset/getMissingAssets", {}
    for body in ({}, dict(keyword="empty"), dict(keyword="absent"), dict(all=True)):
        yield "asset/getUnusedAssets", body
    yield "asset/getAssetCleanupIgnore", {}
    for p in (PDF + ".sya", "assets/unknown.pdf.sya"):
        yield "asset/getFileAnnotation", dict(path=p)
    for p in (PNG, PNG + "?x", SRC, PDF, LOST):
        yield "asset/getImageOCRText", dict(path=p)
    for p in (PNG, SRC, UNUSED, PDF, LOST):
        yield "asset/statAsset", dict(path=p)
    for p in (PNG, SRC, UNUSED, PDF, LOST, SRC + "?x", "bad"):
        yield "asset/findAssetReferences", dict(path=p)
    for paths in ([], [UNUSED], [PNG, PDF, UNUSED], [PNG, PNG]):
        yield "asset/findAssetReferences", dict(paths=paths)
    yield "asset/findAssetReferences", dict(path=PNG, paths=[PDF])
    for word in ("", "plans", "notes", "我的", "日", "我 报", "  日  ", "absent"):
        yield "search/searchTemplate", dict(k=word)
    for word in ("", "图", "星 图", "BOOK", "empty", "20261028", "星际", "absent"):
        yield "search/searchAsset", dict(k=word)
    for word in ("图片", "星际", "book"):
        yield "search/searchAsset", dict(k=word, includeMetadata=True)
    for page in (0, 1, 2, 3, 99):
        yield "search/searchAsset", dict(k="", pageSize=2, page=page)
    for size in (0, 65):
        yield "search/searchAsset", dict(k="", pageSize=size)
    for exts in ([], ["PNG"], [".png", " pdf "], ["md"]):
        yield "search/searchAsset", dict(k="", exts=exts)
    for match in ({}, dict(mode="regex"), dict(mode="regex",value="PNG"), dict(mode="regex",value=3)):
        yield "search/searchAsset", dict(k="",match=match)
    for field, mode, value in (("name", "prefix", "BO"), ("path", "suffix", "png"),
                               ("name", "regex", "^星"), ("", "regex", "^星"), ("other", "prefix", "x"),
                               ("name", "other", "x"), ("name", "suffix", "x"*1025)):
        yield "search/searchAsset", dict(k="", match=dict(field=field, mode=mode, value=value))


BASE = list(cases())
BASE += [(op, {}) for op in sorted({op for op, _ in BASE}) if (op, {}) not in BASE]
RULE_CASES = [("asset/getAssetCleanupIgnore", {}), ("asset/getUnusedAssets", dict(all=True))]
CASES = BASE + RULE_CASES


def run(folder, rules):
    data, db = folder / "workspace/data", folder / "db"
    prepare(data, rules)
    bins = Path(os.environ.get("CARGO_TARGET_DIR", ROOT / "target")) / "debug"
    cli = bins / "obobsang-cli"
    subprocess.run([bins / "examples/api_fixture", data, db], check=True)
    errors, successes = [], set()
    with kernel_api(folder, ROOT.parent / "siyuanVIP/app", ROOT.parent / ".siyuan-dev/SiYuan-Kernel") as go, \
            rust_api(cli, db) as http:
        for path, body in (RULE_CASES if rules else BASE):
            native = post(go, path, body)
            if native["code"] == 0:
                successes.add(path)
                if path == "search/searchTemplate":
                    for tpl in native["data"]["templates"]:
                        # Replace only the known workspace prefix, never arbitrary paths.
                        assert tpl["path"] == str(data / "templates" / tpl["relativePath"])
                        tpl["path"] = str(Path(tpl["path"]).relative_to(data))
            for label, response in (("CLI", query(cli, db, path, body)), ("HTTP", http(path, body))):
                if native != response:
                    errors.append((path, label, body, list(differences(native, response))[:3]))
    if errors:
        for error in errors[::2][:30]:
            print(str(error)[:280])
        raise AssertionError(f"{len(errors)} mismatched responses")
    return successes


if __name__ == "__main__":
    routes = set()
    for with_rules in (False, True):
        with tempfile.TemporaryDirectory(prefix="native-files-") as tmp:
            routes.update(run(Path(tmp), with_rules))
    assert routes == {path for path, _ in CASES}
    print(f"{len(CASES)} requests across {len(routes)} routes matched Go, CLI and HTTP")
