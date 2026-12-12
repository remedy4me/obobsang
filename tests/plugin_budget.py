"""Reproduce scheduler delay in our own disposable worker (Linux, no user data)."""
import json
from pathlib import Path
import signal
import subprocess
import sys
import time

binary = Path(sys.argv[1]).resolve()
source = Path(__file__).with_name("plugin_data.rs").read_text().split(
    'const SCRIPT: &str = r#"', 1)[1].split('"#;', 1)[0]


def exercise(command, pause, success):
    # Reuse the storage boundary checks from plugin_data. Pausing only this
    # child also reproduces the scheduling delay on a many-core idle host.
    payload = json.dumps(dict(source=source, selected=command, snapshot="{}", selection=None,
                              options=json.dumps(dict(name="b", displayName="test", i18n={})))).encode()
    with subprocess.Popen([binary, "--obobsang-plugin-worker"], stdin=subprocess.PIPE,
                          stdout=subprocess.PIPE, stderr=subprocess.PIPE) as child:
        begin = time.monotonic()
        try:
            child.stdin.write(payload)
            child.stdin.close()
            child.stdin = None
            if pause:
                while child.poll() is None and time.monotonic() < begin + 1.5:
                    stat = Path(f"/proc/{child.pid}/stat").read_text().rsplit(")", 1)[1].split()
                    if int(stat[11]) >= 1:  # utime
                        child.send_signal(signal.SIGSTOP)
                        try:
                            time.sleep(pause)
                        finally:
                            child.send_signal(signal.SIGCONT)
                        break
                    time.sleep(.001)
                else:
                    raise RuntimeError("worker finished before scheduler delay")
            out, err = child.communicate(timeout=3)
        finally:
            if child.poll() is None:
                child.kill()
                child.wait()
        elapsed = time.monotonic() - begin
        print(f"{command}: pause={pause}, elapsed={elapsed:.3f}s, code={child.returncode}")
        if success:
            assert child.returncode == 0 and json.loads(out)["messages"][-1] == "limits ok", err
        else:
            assert child.returncode == 1 and not out and elapsed >= .45, err


exercise("limits", 0, True)
exercise("limits", .65, True)
exercise("loop", 0, False)
exercise("limits", 2.1, False)
