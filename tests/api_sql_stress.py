"""Linux, disposable 10,000-document SQL projection workload (not desktop RSS)."""
import json
import os
from pathlib import Path
import subprocess
import tempfile
import time

from api_native import BOX, ROOT


def measure(cli, db, sql):
    start = time.monotonic()
    # The worker writes only a count or three IDs. wait4 reports this CLI's
    # own RSS, excluding the synthetic importer and the original kernel.
    with subprocess.Popen([cli, "query", db, "/api/query/sql"], stdin=subprocess.PIPE,
                          stdout=subprocess.PIPE) as child:
        child.stdin.write(json.dumps(dict(stmt=sql)).encode())
        child.stdin.close()
        out = child.stdout.read()
        _, status, usage = os.wait4(child.pid, 0)
        child.returncode = os.waitstatus_to_exitcode(status)
        assert child.returncode == 0
    print(f"{time.monotonic()-start:.3f} s, peak RSS {usage.ru_maxrss / 1024:.2f} MiB, {sql}")
    result = json.loads(out)
    assert result["code"] == 0 and not result["truncated"], result
    return result["data"]


if __name__ == "__main__":
    bins = Path(os.environ.get("CARGO_TARGET_DIR", ROOT / "target")) / "debug"
    with tempfile.TemporaryDirectory(prefix="sql-memory-") as tmp:
        root = Path(tmp)
        db = root / "db"
        tree = root / "data" / BOX
        (tree / ".siyuan").mkdir(parents=True)
        (tree / ".siyuan/conf.json").write_text('{"name":"Stress"}')
        for i in range(10000):
            key = f"20261027110100-t{i:06d}"
            para = f"20261027110100-p{i:06d}"
            document = dict(Type="NodeDocument", Spec="2", ID=key,
                            Properties=dict(id=key, title=f"Sample {i}"), Children=[
                                dict(Type="NodeParagraph", ID=para, Properties=dict(id=para),
                                     Children=[dict(Type="NodeText", Data=f"Line {i}")])])
            (tree / (key + ".sy")).write_text(json.dumps(document))
        subprocess.run([bins / "examples/api_fixture", root / "data", db], check=True)
        cli = bins / "obobsang-cli"
        assert measure(cli, db, "select count(*) n from blocks") == [{"n": 20000}]
        rows = measure(cli, db, "select id from blocks where content like '%Line%' order by id limit 3")
        assert rows == [{"id": f"20261027110100-p{i:06d}"} for i in range(3)]
