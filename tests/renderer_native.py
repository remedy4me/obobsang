"""Offline differential fixture for the vendored SiYuan 3.9.0-beta.11 desktop UI.

Run from the project root with python3 -B tests/renderer_native.py.
Never reads a user's workspace or sends an unredacted response to disk.
"""
import argparse
import ctypes
import gzip
import json
import os
from pathlib import Path
import re
import subprocess
import tempfile
from unittest.mock import patch

from api_native import post as send, kernel_api, ROOT


def post(base, path, args):
    try:
        return send(base, path, args)
    except ConnectionResetError:
        # Dev-mode kernel occasionally closes a chunked response. Only replay reads.
        if not path.split("/")[-1].startswith("get"):
            raise
        return send(base, path, args)

OUT = ROOT / "src/renderer_config"
APP = ROOT.parent / "siyuanVIP/app"
KERNEL = ROOT.parent / ".siyuan-dev/SiYuan-Kernel"


def no_network():
    # The child may reply over an accepted loopback TCP socket but not initiate
    # connections, send datagrams or use io_uring. Fail closed if unavailable.
    sec = ctypes.CDLL("libseccomp.so.2")
    sec.seccomp_init.restype = ctypes.c_void_p
    ctx = ctypes.c_void_p(sec.seccomp_init(0x7fff0000))
    if not ctx:
        raise RuntimeError("seccomp")
    for syscall in (b"connect", b"sendto", b"sendmsg", b"sendmmsg", b"io_uring_setup"):
        number = sec.seccomp_syscall_resolve_name(syscall)
        if number < 0 or sec.seccomp_rule_add(ctx, 0x50001, number, 0):
            raise RuntimeError(syscall)
    if sec.seccomp_load(ctx):
        raise RuntimeError("cannot block outbound connections")


def sanitize(response):
    conf = response["data"]["conf"]
    response["data"]["revision"] = 0
    conf["stat"] = dict.fromkeys(conf["stat"], 0)
    assert conf["system"]["kernelVersion"] == "3.9.0-beta.11"
    assert conf["lang"] == "zh-CN" and not conf["keymap"]
    conf.update(serverAddrs=[], api={"token": ""}, logLevel="info",
                snippet={"enabledJS": False, "enabledCSS": False})
    conf.pop("ai", None)
    for key in ("aiModelId","reasoningEffort"):
        conf["ocr"].pop(key, None)
    conf["system"].update(id="", name="", osPlatform="", downloadInstallPkg=False,
                          disabledFeatures=["ai", "ai-unrestricted-providers"])
    conf["editor"]["plantUMLServePath"] = ""
    conf["onboarding"].update(chooseAppearance=False, newUser=False, dismissed=True)
    conf["bazaar"]["petalDisabled"] = True
    conf["langs"] = [v for v in conf["langs"] if v["name"] == "zh-CN"]
    conf["appearance"]["notifications"]["browserCompatibility"] = False
    for field in ("homeDir", "workspaceDir", "appDir", "confDir", "dataDir"):
        assert conf["system"][field] == ""
    assert all(not conf[k] for k in ["cookieKey", "userData", "mcpOAuth", "accessAuthCode"])
    assert not re.search(r"://|/tmp/|/home/|/workspace/|[a-f0-9]{32}", json.dumps(conf))
    return response


def shortcuts():
    # Read declarative defaults, without executing JS. Apply the platform overrides
    # from boot/globalEvent/commonHotkey.ts used by the Linux desktop renderer.
    source = (APP / "src/constants.ts").read_text().split("readonly SIYUAN_KEYMAP:")[1].split("plugin: {}")[0]
    current = {"general": {}, "editor": {}, "plugin": {}}
    group = current["general"]
    for line in source.splitlines():
        if found := re.fullmatch(r"            (\w+): \{", line):
            group = current["editor"][found[1]] = {}
        if "default:" in line:
            name, value = line.split(": {default: ")
            key = json.loads(value.split(", custom:")[0])
            group[name.strip().strip('"')] = key
    dock = (APP / "src/util/dockKeymap.ts").read_text().split("const dockKeys = ")[1].split(";")[0]
    for name, digit in re.findall(r'(\w+): "(\d)"', dock):
        current["general"][name] = "⌥" + digit
    current["editor"]["general"].update(redo="⌘Y", selectToPageStart="⇧⌘Home", selectToPageEnd="⇧⌘End")
    for key in ("agentChat", "agentSend"):
        current["general"].pop(key, None)
    for key in ("ai", "aiWriting"):
        current["editor"]["general"].pop(key, None)
    assert current["general"]["fileTree"] == "⌥1"
    return current


def check(out, value, update):
    if update:
        out.write_text(json.dumps(value, ensure_ascii=False, indent=2) + "\n")
    assert json.loads(out.read_text()) == value, out.name


def run():
    parser = argparse.ArgumentParser()
    parser.add_argument("--regenerate", action="store_true")
    parser.add_argument("--probe", type=Path, help="local renderer_probe binary for differential checks")
    args = parser.parse_args()
    check(OUT / "shortcuts.json", shortcuts(), args.regenerate)
    styles = APP / "stage/protyle/js/highlight.js/styles"
    names = sorted(p.relative_to(styles).as_posix().removesuffix(".min.css") for p in styles.rglob("*.min.css"))
    assert len(names) > 100 and all(re.fullmatch(r"(?:base16/)?[\w.-]+", k) for k in names)
    check(OUT / "styles.json", names, args.regenerate)
    popen = subprocess.Popen
    with tempfile.TemporaryDirectory() as tmp:
        folder = Path(tmp)
        (folder / "workspace").mkdir()
        with patch("subprocess.Popen", lambda *a, **kw: popen(*a, **kw, preexec_fn=no_network)), \
             patch.dict(os.environ, {"LANG": "zh_CN.UTF-8", "LC_ALL": "zh_CN.UTF-8"}), \
             kernel_api(folder, APP, KERNEL) as base:
            response = sanitize(post(base, "system/getConf", {}))
            check(OUT / "zh-CN.json", response, args.regenerate)
            emoji = post(base, "system/getEmojiConf", {})
            assert emoji["data"][0]["items"] == []
            path = OUT / "emojis.json.gz"
            if args.regenerate:
                payload = json.dumps(emoji, ensure_ascii=False, separators=(",", ":")).encode()
                path.write_bytes(gzip.compress(payload, mtime=0))
            assert json.loads(gzip.decompress(path.read_bytes())) == emoji
            if args.probe:
                compare(base, args.probe)
    print("SiYuan renderer defaults and emoji: OK")


def compare(base, probe):
    def keymap(data):
        if isinstance(data, str):
            return {"default": data, "custom": data}
        return {k: keymap(v) for k, v in data.items()}

    def patch_section(namespace, **changes):
        return "setting/patch", {namespace: changes}

    def section(name):
        return "setting/getSection", {"namespace": name}

    cases = [
        ("system/getConf", {}), ("system/version", {}), ("system/getEmojiConf", {}),
        ("setting/getCloudUser", {}), ("setting/getCloudUser", {"cached": True}),
        ("system/getWorkspaceInfo", {}), ("system/getNetwork", {}),
        ("system/getCustomFonts", {}), ("setting/getBootAppearances", {}),
        ("setting/getPublish", {}), ("system/getChangelog", {"force": False}),
        section("system"), section("tag"), section("none"), section("editor"),
        patch_section("keymap", **keymap(shortcuts())), section("keymap"),
        patch_section("editor", fontSize=23, fullWidth=False, markdown={"inlineSup": False}),
        section("editor"), patch_section("appearance", mode=1, modeOS=False),
        section("appearance"), section("editor"),
        patch_section("editor", fontSize=None), section("editor"),
        ("setting/setEditorReadOnly", {"readonly": True}), section("editor"),
        patch_section("search", limit=96, heading=False), section("search"),
        patch_section("fileTree", openFilesUseCurrentTab=True), section("fileTree"),
        ("graph/setGraphConf", {"type": "local", "conf": {"dailyNote": True, "type": {"tag": True}}}),
        section("graph"), ("graph/resetLocalGraph", {}), section("graph"),
        ("system/setAppearanceMode", {"mode": 0}), section("appearance"),
        patch_section("appearance", codeBlockThemeDark="github-dark"),
        section("appearance"), section("uiLayout"), section("export"), section("flashcard"),
        section("repo"), section("publish"), section("ocr"), section("variables"),
        ("graph/resetGraph", {}), section("graph"),
        patch_section("keymap", general={"config": {"default": "⌥P", "custom": "⌥F4",
            "bindings": {"version": 1, "keys": ["⌥F4", "F2"], "priority": {"F2": 1}}}}),
        section("keymap"),
    ]
    raw = "".join(json.dumps(["/api/" + path, values]) + "\n" for path, values in cases)
    lines = subprocess.check_output([probe.resolve()], input=raw.encode(), timeout=15).splitlines()
    assert len(lines) == len(cases)
    revisions = {}
    for index, ((path, args), line) in enumerate(zip(cases, lines)):
        actual = json.loads(line)
        native = post(base, path, args)
        if path == "system/getConf":
            sanitize(native)
        if path == "system/setAppearanceMode":
            native["data"]["appearance"]["notifications"]["browserCompatibility"] = False
        if path == "system/getWorkspaceInfo":
            native["data"]["workspaceDir"] = ""
        if path == "setting/getSection" and native["data"]:
            n, a = native["data"], actual["data"]
            namespace = args["namespace"]
            # The Tauri profile omits the disabled provider namespace.
            assert n["conf"].pop("ai", None) is None
            if namespace == "ocr":
                for key in ("aiModelId", "reasoningEffort"):
                    assert n["conf"]["ocr"].pop(key) == ""
            if namespace == "system":
                n["conf"]["api"]["token"] = ""
                n["conf"]["system"].update(id="", name="", osPlatform="", downloadInstallPkg=False,
                                            disabledFeatures=["ai", "ai-unrestricted-providers"])
            if namespace == "appearance":
                n["conf"]["appearance"]["notifications"]["browserCompatibility"] = False
            if namespace == "editor":
                n["conf"]["editor"]["plantUMLServePath"] = ""
            # The kernel emits additional asynchronous startup notifications.
            # Each namespace must nevertheless have a monotone revision.
            current = (n.pop("revision"), a.pop("revision"))
            previous = revisions.get(namespace, (0, 0))
            assert all(now >= old for now, old in zip(current, previous))
            revisions[namespace] = current
        if native != actual:
            from api_native import differences
            key = next(differences(native, actual)).split("=")[0]
            raise AssertionError(f"case {index} {path}: mismatch at {key}")
    print(f"Original kernel and Rust desktop adapter: {len(lines)} responses matched")


if __name__ == "__main__":
    run()
