"""Offline, generated credentials and S3 platform. Never reads AWS profiles."""

import argparse
import base64
from concurrent.futures import ThreadPoolExecutor
from contextlib import contextmanager
from datetime import datetime, timezone
import hashlib
import hmac
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
import json
import os
from pathlib import Path
import re
import secrets
import shutil
import subprocess
import sys
import tempfile
from threading import Lock, Thread
from urllib.parse import parse_qsl, quote, urlsplit
from xml.sax.saxutils import escape

sys.dont_write_bytecode = True
from dejavu import HERE, WORKSPACE, compare, fixture
from webdav_compat import line, local


def build(root, args):
    for name in ("go.mod", "go.sum"):
        shutil.copyfile(args.kernel / name, root / name)
    env = dict(os.environ, GOENV="off", GOFLAGS="", GOWORK="off", GOPROXY="off",
               GOSUMDB="off", GOTOOLCHAIN="local", GONOPROXY="none")
    tool = args.toolchain.resolve()
    env.update(GOROOT=str(tool / "go"), GOPATH=str(tool / "gopath"),
               GOMODCACHE=str(tool / "gopath/pkg/mod"), GOCACHE=str(tool / "go-cache"))
    binary = root / "native"
    subprocess.run([tool / "go/bin/go", "build", "-mod=readonly", "-o", binary, HERE / "s3.go"],
                   cwd=root, env=env, check=True)
    return binary


def sha(value):
    return hashlib.sha256(value).hexdigest()


def mac(secret, data):
    return hmac.new(secret, data.encode(), hashlib.sha256).digest()


def check_signature(r, body, cfg):
    # Independent SigV4 verification of the actual wire URI, payload and headers
    # from both the AWS Go SDK and Rust. Decode no secret material from the host.
    auth = re.fullmatch(r"AWS4-HMAC-SHA256 Credential=([^/]+)/([^,]+),\s*SignedHeaders=([^,]+),\s*Signature=([a-f0-9]{64})",
                        r.headers.get("authorization", ""))
    if not auth or auth[1] != cfg["access_key"]:
        return False
    stamp = r.headers.get("x-amz-date", "")
    if not re.fullmatch(r"\d{8}T\d{6}Z", stamp):
        return False
    if auth[2] != f"{stamp[:8]}/{cfg['region']}/s3/aws4_request":
        return False
    if r.headers.get("x-amz-security-token") != cfg.get("session_token"):
        return False
    names = auth[3].split(";")
    if names != sorted(set(names)) or not {"host", "x-amz-date"} <= set(names):
        return False
    for key in ("x-amz-security-token", "if-match", "if-none-match"):
        if key in r.headers and key not in names:
            return False
    payload = r.headers.get("x-amz-content-sha256", "")
    if payload != sha(body):
        return False
    u = urlsplit(r.path)
    params = sorted((quote(k, safe=""), quote(v, safe="")) for k, v in parse_qsl(u.query, keep_blank_values=True))
    query = "&".join(k + "=" + v for k, v in params)
    headers = "".join(f"{name}:{' '.join(r.headers.get(name, '').split())}\n" for name in names)
    canonical = "\n".join([r.command, u.path, query, headers, auth[3], payload])
    message = "\n".join(["AWS4-HMAC-SHA256", stamp, auth[2], sha(canonical.encode())])
    key = ("AWS4" + cfg["secret_key"]).encode()
    for part in auth[2].split("/"):
        key = mac(key, part)
    return hmac.compare_digest(mac(key, message).hex(), auth[4])


def etag(data):
    return '"' + sha(data) + '"'


class Bucket:
    def __init__(self):
        self.settings = dict(region="us-test-1", bucket="snapshot-test", path_style=True,
                             access_key=secrets.token_hex(10), secret_key=secrets.token_urlsafe(35),
                             key=base64.b64encode(secrets.token_bytes(32)).decode())
        self.files = {}
        self.mode = None
        self.requests = []
        self.lock = Lock()
        self.verified = 0
        self.rejected = 0
        self.version = 0

    @contextmanager
    def fault(self, mode):
        self.mode = mode
        try:
            yield
        finally:
            self.mode = None


class Handler(BaseHTTPRequestHandler):
    protocol_version = "HTTP/1.1"
    disable_nagle_algorithm = True

    def handle_one_request(self):
        try:
            super().handle_one_request()
        except (BrokenPipeError, ConnectionResetError):
            # Clients may close immediately after receiving a 4xx status.
            self.close_connection = True

    def log_message(self, *args):
        pass

    def send(self, code, data=b"", **headers):
        self.send_response(code)
        self.send_header("Content-Length", str(len(data)))
        self.send_header("Last-Modified", "Sat, 01 Jan 2022 00:00:00 GMT")
        for k, v in headers.items():
            self.send_header(k, v)
        self.end_headers()
        if data and self.command != "HEAD":
            self.wfile.write(data)

    def error(self, code, name):
        self.send(code, f"<Error><Code>{name}</Code></Error>".encode(), **{"Content-Type": "application/xml"})

    def listing(self, state, args):
        name, files = state.settings["bucket"], state.files
        prefix = args.get("prefix", "")
        marker = args.get("marker", "")
        if prefix not in ("repo/refs/", "repo/refs/latest"):
            return self.error(400, "BadPrefix")
        keys = sorted(k for k in files if k.startswith(prefix) and k > marker)
        truncated = len(keys) > 2
        parts = ['<ListBucketResult xmlns="http://s3.amazonaws.com/doc/2006-03-01/">',
                 f"<Name>{name}</Name><Prefix>{prefix}</Prefix><Marker>{escape(marker)}</Marker>",
                 f"<IsTruncated>{str(truncated).lower()}</IsTruncated>"]
        for key in keys[:2]:
            data = files[key]
            raw = key if state.mode != "unsafe-key" else "repo/refs/latest-2-../../outside"
            tag = etag(data).replace('"', "&quot;")
            parts.append(f"<Contents><Key>{raw}</Key><LastModified>2025-01-01T00:00:00Z</LastModified>"
                         f"<ETag>{tag}</ETag><Size>{len(data)}</Size><StorageClass>STANDARD</StorageClass></Contents>")
        if truncated:
            value = keys[1] if state.mode != "bad-marker" else "bad"
            parts.append(f"<NextMarker>{value}</NextMarker>")
        parts.append("</ListBucketResult>")
        raw = "".join(parts)
        if state.mode == "doctype":
            raw = "<!DOCTYPE ListBucketResult>" + raw
        if state.mode == "empty-list":
            raw = "<ListBucketResult/>"
        return self.send(200, raw.encode(), **{"Content-Type": "application/xml"})

    def handle_s3(self):
        state = self.server.state
        body = self.rfile.read(int(self.headers.get("content-length", "0")))
        uri = urlsplit(self.path)
        root = "/storage/" + state.settings["bucket"]
        key = uri.path.removeprefix(root).removeprefix("/")
        with state.lock:
            state.requests.append((self.command, key, uri.query))
            if not check_signature(self, body, state.settings):
                state.rejected += 1
                return self.error(403, "SignatureDoesNotMatch")
            state.verified += 1
            if not uri.path.startswith(root):
                return self.error(404, "NoSuchBucket")
            if not key and self.command == "GET":
                return self.listing(state, dict(parse_qsl(uri.query)))
            if not key.startswith("repo/") or ".." in key:
                return self.error(400, "BadKey")
            files = state.files
            if self.command in ("HEAD", "GET"):
                if state.mode == "redirect" and key == "repo/refs/latest":
                    return self.send(307, Location="/no-follow")
                if key not in files:
                    return self.error(404, "NoSuchKey")
                version = {"x-amz-version-id": str(state.version)} if key == "repo/refs/latest" else {}
                return self.send(200, files[key], ETag=etag(files[key]), **version)
            if state.mode == "race" and self.command == "PUT" and key == "repo/refs/latest":
                files[key] = b"a" * 40
            if state.mode != "ignore-conditions":
                if self.headers.get("If-None-Match") == "*" and key in files:
                    return self.error(412, "PreconditionFailed")
                if "If-Match" in self.headers and (key not in files or etag(files[key]) != self.headers["If-Match"]):
                    return self.error(412, "PreconditionFailed")
            if self.command == "PUT":
                if state.mode == "lost-sequence" and key.startswith("repo/refs/latest-"):
                    return self.error(503, "SlowDown")
                if key == "repo/refs/latest":
                    state.version += 1
                files[key] = body
                return self.send(200, ETag=etag(body))
            if self.command == "DELETE":
                files.pop(key, None)
                return self.send(204)
            return self.error(405, "MethodNotAllowed")

    do_GET = do_HEAD = do_PUT = do_DELETE = handle_s3


@contextmanager
def server():
    state = Bucket()
    with ThreadingHTTPServer(("127.0.0.1", 0), Handler) as http:
        state.settings["endpoint"] = f"http://127.0.0.1:{http.server_port}/storage"
        http.state = state
        thread = Thread(target=http.serve_forever, daemon=True)
        thread.start()
        try:
            yield state
        finally:
            http.shutdown()
            thread.join(timeout=5)


def native(binary, settings, root, action):
    if action == "pull":
        (root / "data").mkdir(parents=True)
        (root / "data/placeholder").write_text("temporary")
    # Even the AWS Go SDK's default-config loader sees only this empty
    # synthetic environment. The helper restricts all dials to the test host.
    home = root / "home"
    home.mkdir()
    empty = home / "empty"
    empty.touch()
    env = dict(HOME=str(home), AWS_EC2_METADATA_DISABLED="true", AWS_CONFIG_FILE=str(empty),
               AWS_SHARED_CREDENTIALS_FILE=str(empty), AWS_REGION=settings["region"])
    result = subprocess.run([binary, action, root], cwd=root, env=env, input=line(settings),
                            capture_output=True, timeout=90)
    if result.returncode:
        text = result.stderr.decode(errors="replace")
        for key in ("key", "secret_key", "access_key", "endpoint"):
            text = text.replace(settings[key], "[redacted]")
        raise AssertionError((action, text[-420:]))


def s3(cli, settings, *args, reject=False):
    result = subprocess.run([cli, *args], input=line(settings), capture_output=True, timeout=90,
                            env={"HTTP_PROXY": "http://127.0.0.1:1", "NO_PROXY": ""})
    for key in ("key", "secret_key", "access_key", "endpoint", "session_token"):
        if settings.get(key):
            assert settings[key].encode() not in result.stdout + result.stderr
    if reject:
        assert result.returncode != 0
        return result.stderr.decode()
    if result.returncode:
        raise AssertionError((args, result.stderr.decode()))
    return json.loads(result.stdout)


def round_trip(cli, binary, root, state):
    cfg = state.settings
    source = root / "from-go"
    expected = fixture(source / "data", True)
    native(binary, cfg, source, "push")
    primary = "repo/refs/latest"
    first = state.files[primary].decode()
    assert state.files[f"{primary}-1-{first}"] == first.encode()
    assert "repo/lock-sync" not in state.files
    print("Go DejaVu and the pinned AWS SDK published a signed snapshot")
    head = s3(cli, cfg, "s3-head")
    assert head["latest"] == first and head["sequence_current"] and head["indexes"] == 1
    downloaded, data = root / "download", root / "restored"
    assert s3(cli, cfg, "s3-pull", downloaded) == head
    local(cli, cfg, "repo-restore", downloaded, data)
    compare(data, expected)
    expected["新增.txt"] = b"incremental"
    (data / "新增.txt").write_bytes(expected["新增.txt"])
    new_repo = root / "update"
    tip = local(cli, cfg, "repo-create", data, new_repo, downloaded)["id"]
    published = s3(cli, cfg, "s3-push", new_repo, head["token"])
    assert published["latest"] == tip and published["sequence_current"] and published["uploaded"] == 2
    assert state.files[f"{primary}-2-{tip}"] == tip.encode()
    assert any("marker=" in query for _, _, query in state.requests)
    native(binary, cfg, root / "readback", "pull")
    compare(root / "readback/data", expected)
    assert state.rejected == 0
    print("Rust incremental publication and paginated sequence verified by Go")
    return {"published": published, "verified_files": len(expected), "signed_requests": state.verified}


def safety(cli, binary, root, state):
    cfg = state.settings
    cfg["session_token"] = secrets.token_urlsafe(50)
    primary, lock = "repo/refs/latest", "repo/lock-sync"
    assert s3(cli, cfg, "s3-head")["token"] == "empty"
    for field in ("region", "access_key", "secret_key", "session_token"):
        s3(cli, dict(cfg, **{field: secrets.token_hex(12)}), "s3-head", reject=True)
    assert state.rejected == 4
    initial, data = root / "new-repo", root / "small"
    expected = fixture(data, False)
    start = local(cli, cfg, "repo-create", data, initial)["id"]
    with state.fault("ignore-conditions"):
        s3(cli, cfg, "s3-push", initial, "empty", reject=True)
    assert not state.files
    first = s3(cli, cfg, "s3-push", initial, "empty")
    assert first["latest"] == start and first["sequence_current"] and first["lease_released"]
    assert state.files[f"{primary}-1-{start}"] == start.encode()
    for mode in ("unsafe-key", "doctype", "empty-list", "redirect"):
        with state.fault(mode):
            s3(cli, cfg, "s3-head", reject=True)
    assert not any("outside" in path or "no-follow" in path for _, path, _ in state.requests)
    head = s3(cli, cfg, "s3-head")
    state.version += 1
    s3(cli, cfg, "s3-push", initial, head["token"], reject=True)
    current = s3(cli, cfg, "s3-head")
    assert current["latest"] == start and current["token"] != head["token"]
    state.files[lock] = line({"deviceID": "foreign", "time": int(datetime.now(timezone.utc).timestamp()*1000)})
    s3(cli, cfg, "s3-push", initial, current["token"], reject=True)
    assert lock in state.files
    del state.files[lock]
    print("Verified temporary credentials, malformed listings, lock and version-id guards")

    branches = {}
    for i in range(2):
        (data / "change.txt").write_text(f"branch {i}")
        branch = root / f"branch-{i}"
        tip = local(cli, cfg, "repo-create", data, branch, initial)["id"]
        branches[tip] = (branch, f"branch {i}".encode())

    def publish(pair):
        path, _ = pair
        try:
            return s3(cli, cfg, "s3-push", path, current["token"])["latest"]
        except AssertionError as e:
            if "其他设备" not in str(e):
                raise
            return None

    with ThreadPoolExecutor(max_workers=2) as pool:
        winners = list(filter(None, pool.map(publish, branches.values())))
    assert len(winners) == 1
    tip, = winners
    winner, body = branches[tip]
    assert state.files[primary] == tip.encode() and lock not in state.files
    assert state.files[f"{primary}-2-{tip}"] == tip.encode()
    with state.fault("bad-marker"):
        s3(cli, cfg, "s3-head", reject=True)
    expected["change.txt"] = body
    token = cfg.pop("session_token")
    native(binary, cfg, root / "from-rust", "pull")
    compare(root / "from-rust/data", expected)
    cfg["session_token"] = token
    # Go's newest sequence is a read fallback. Never write when it is
    # inconsistent with an absent or stale primary.
    original = state.files.pop(primary)
    for stale in (None, start.encode()):
        if stale:
            state.files[primary] = stale
        recovered = s3(cli, cfg, "s3-head")
        assert recovered["latest"] == tip and not recovered["sequence_current"]
        s3(cli, cfg, "s3-push", winner, recovered["token"], reject=True)
        assert state.files.get(primary) == stale
    fallback = root / "fallback"
    assert s3(cli, cfg, "s3-pull", fallback)["latest"] == tip
    state.files[primary] = original
    latest = s3(cli, cfg, "s3-head")
    # Sequence renumbered without changing the primary reference or ETag.
    extra = f"{primary}-3-{tip}"
    state.files[extra] = tip.encode()
    s3(cli, cfg, "s3-push", winner, latest["token"], reject=True)
    state.files[extra] = b"f"*40
    s3(cli, cfg, "s3-head", reject=True)
    del state.files[extra]
    duplicate = f"{primary}-2-{start}"
    state.files[duplicate] = start.encode()
    s3(cli, cfg, "s3-head", reject=True)
    del state.files[duplicate]
    print("Only one concurrent publisher succeeded. Read-only fallback and sequence changes verified")

    final = root / "final"
    expected["change.txt"] = b"sequence repair"
    (data / "change.txt").write_bytes(expected["change.txt"])
    last = local(cli, cfg, "repo-create", data, final, winner)["id"]
    with state.fault("race"):
        s3(cli, cfg, "s3-push", final, latest["token"], reject=True)
    assert state.files[primary] == b"a"*40 and lock not in state.files
    state.files[primary] = original
    with state.fault("lost-sequence"):
        partial = s3(cli, cfg, "s3-push", final, latest["token"])
    assert partial["latest"] == last and not partial["sequence_current"] and not partial["catalog_current"]
    repair = s3(cli, cfg, "s3-head")
    assert repair["latest"] == last and not repair["sequence_current"]
    success = s3(cli, cfg, "s3-push", final, repair["token"])
    assert success["sequence_current"] and success["catalog_current"] and success["uploaded"] == 0
    assert state.files[f"{primary}-3-{last}"] == last.encode()
    assert s3(cli, cfg, "s3-head")["indexes"] == 3
    del cfg["session_token"]
    native(binary, cfg, root / "repaired", "pull")
    compare(root / "repaired/data", expected)
    print("CAS conflict rejected, sequence repaired, Go verified all final bytes")
    return {"first": first, "repaired": success, "winner": tip, "rejected_signatures": state.rejected,
            "verified_signatures": state.verified, "history_entries": 3}


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("cli", type=Path)
    parser.add_argument("--kernel", type=Path, default=WORKSPACE / "siyuanVIP/kernel")
    parser.add_argument("--toolchain", type=Path, default=WORKSPACE / ".siyuan-dev")
    parser.add_argument("--report", type=Path)
    args = parser.parse_args()
    with tempfile.TemporaryDirectory(prefix="obobsang-s3-") as tmp:
        root = Path(tmp)
        binary = build(root, args)
        with server() as state:
            report = round_trip(args.cli.resolve(), binary, root, state)
        with server() as state:
            report["safety"] = safety(args.cli.resolve(), binary, root, state)
        if args.report:
            with args.report.open("x", encoding="utf-8") as out:
                json.dump(report, out, indent=2)
                out.write("\n")


if __name__ == "__main__":
    main()
