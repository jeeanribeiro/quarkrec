"""Sample an already running process. Requires psutil. Never starts capture."""
import argparse
import csv
import os
import pathlib
import time

import psutil

parser = argparse.ArgumentParser(description=__doc__)
parser.add_argument("pid", type=int)
parser.add_argument("out", type=pathlib.Path)
parser.add_argument("--seconds", type=int, default=60)
parser.add_argument("--interval", type=float, default=1)
args = parser.parse_args()
if args.seconds < 1 or args.interval < 0.1:
    parser.error("Use a positive duration and an interval of at least 0.1 seconds")
process = psutil.Process(args.pid)
start = time.monotonic()
cores = os.cpu_count() or 1
process.cpu_percent()
with args.out.open("x", newline="", encoding="utf-8") as out:
    rows = csv.writer(out)
    rows.writerow(["seconds", "rss_bytes", "cpu_percent_of_machine", "threads", "handles_or_fds"])
    while time.monotonic() - start < args.seconds:
        time.sleep(args.interval)
        handles = process.num_handles() if os.name == "nt" else process.num_fds()
        rows.writerow([round(time.monotonic() - start, 3), process.memory_info().rss,
                       round(process.cpu_percent() / cores, 3), process.num_threads(), handles])
        out.flush()
