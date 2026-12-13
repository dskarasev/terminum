#!/usr/bin/env python3
# SPDX-License-Identifier: AGPL-3.0-only OR LicenseRef-Commercial
"""AC-298. Comparable product samples for the quiet nightly, using private servers."""
import os
from pathlib import Path
import re
import subprocess
import sys
import tempfile

import gate_record
from testrun import short_tmp
from worktree import git


def collect(command):
    run = subprocess.run(command, text=True, stdout=subprocess.PIPE)
    print(run.stdout, end="", flush=True)
    if run.returncode not in (0, 1):
        raise RuntimeError(f"benchmark exited {run.returncode}")
    return run.stdout


def readings(echo, listing):
    keys = re.search(r"keys 200/200, missed 0 .*?p95 ([\d.]+) ms", echo)
    files = re.search(r"entries=10000 runs=20 cold_ms .*?p95=(\d+).*?page_ms .*?p95=(\d+).*?rss_max_mb=(\d+)", listing)
    if not keys or not files:
        raise ValueError("Incomplete benchmark sample")
    return dict(zip(("echo_ms", "listing_ms", "page_ms", "rss_mb"),
                    map(float, [keys[1], *files.groups()]), strict=True))


def main():
    root = Path(__file__).resolve().parents[1]
    os.chdir(root)
    commit = git("rev-parse", "HEAD", cwd=root)
    os.environ["TERMINUMD_BIN"] = str(root / "terminumd/target/debug/terminumd")
    echo = collect([sys.executable, "scripts/bench_echo.py"])
    with tempfile.TemporaryDirectory(dir=short_tmp(), prefix="tm-perf-") as directory:
        for i in range(10000):
            (Path(directory) / f"entry-{i:05}").touch()
        listing = collect(["bash", "scripts/bench_ls.sh", directory, "20"])
    if git("status", "--porcelain", cwd=root) or git("rev-parse", "HEAD", cwd=root) != commit:
        raise RuntimeError("The benchmark checkout changed")
    gate_record.append(root, {"kind": "performance", "commit": commit, "metrics": readings(echo, listing)})


if __name__ == "__main__":
    main()
