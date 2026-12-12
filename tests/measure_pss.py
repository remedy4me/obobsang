"""Sample Linux PSS for a running GUI process and its descendants, without stopping it."""
import argparse
import json
from pathlib import Path
from statistics import median
import time

PROC = Path("/proc")


def identity(pid):
    fields = (PROC / str(pid) / "stat").read_text().rsplit(")", 1)[1].split()
    return int(fields[1]), int(fields[19])  # parent PID and process start ticks


def sample(root, started):
    children = {}
    for directory in PROC.iterdir():
        if not directory.name.isdecimal():
            continue
        pid = int(directory.name)
        try:
            parent, ticks = identity(pid)
            children.setdefault(parent, []).append((pid, ticks))
        except (OSError, ValueError):
            continue
    processes = []
    queue = [(root, started)]
    for pid, ticks in queue:
        directory = PROC / str(pid)
        try:
            name = (directory / "comm").read_text().strip()
            with (directory / "smaps_rollup").open() as handle:
                kib = next(int(line.split()[1]) for line in handle if line.startswith("Pss:"))
            if identity(pid)[1] != ticks:
                raise RuntimeError(f"process {pid} changed during sample")
        except (OSError, StopIteration) as error:
            raise RuntimeError(f"incomplete process measurement for {pid}") from error
        queue.extend(children.get(pid, []))
        processes.append(dict(pid=pid, name=name, pss_kib=kib))
    total = sum(p["pss_kib"] for p in processes) / 1024
    return dict(pss_mib=round(total, 2), processes=processes)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("pid", type=int)
    parser.add_argument("--delay", type=float, default=9)
    parser.add_argument("--interval", type=float, default=2)
    parser.add_argument("--count", type=int, default=3)
    parser.add_argument("--require", action="append", default=[], help="required process name")
    options = parser.parse_args()
    if options.count < 1 or min(options.delay, options.interval) < 0:
        parser.error("count must be positive and durations must be nonnegative")
    started = identity(options.pid)[1]
    samples = []
    for index in range(options.count):
        time.sleep(options.interval if index else options.delay)
        result = sample(options.pid, started)
        missing = set(options.require) - {p["name"] for p in result["processes"]}
        if missing:
            raise RuntimeError(f"missing required processes: {sorted(missing)}")
        samples.append(result["pss_mib"])
        print(json.dumps(result), flush=True)
    print(json.dumps(dict(median_pss_mib=median(samples))))
