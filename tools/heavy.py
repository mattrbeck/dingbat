#!/usr/bin/env python3
"""heavy.py <command...>: one heavy build or test at a time, across agents.

A hung job cannot keep the lock: it is killed, with everything it started, when
  - it has printed nothing and used next to no CPU for HEAVY_QUIET s (600), or
  - it has run for HEAVY_MAX s (2700).
The exit code is then 124. Starts, ends, kills and waits over HEAVY_WAIT s (600)
go to <HEAVY_DIR>/heavy.log, one line each; watch it for "KILLED" and "WAITING".
Output redirected to a file counts as progress; a pipe's cannot be seen, so only
CPU counts then.
"""
import os
import shutil
import signal
import subprocess
import sys
import time

DIR = os.environ.get("HEAVY_DIR") or os.path.expanduser("~/.cache/dingbat-heavy")
LOCK = os.path.join(DIR, "heavy.lock")
MAX, QUIET, WAIT = (int(os.environ.get(k) or d) for k, d in
                    (("HEAVY_MAX", 2700), ("HEAVY_QUIET", 600), ("HEAVY_WAIT", 600)))
TICK = min(5, QUIET / 4, MAX / 4)
cmd = sys.argv[1:]
name = " ".join(cmd)[:160]


def log(what):
    with open(os.path.join(DIR, "heavy.log"), "a") as f:
        f.write(f"{time.strftime('%m-%d %H:%M:%S')} {os.getpid()} {what}\n")


def holder():
    try:
        with open(os.path.join(LOCK, "pid")) as f:
            return int(f.read())
    except (OSError, ValueError):
        return 0


def alive(pid):
    try:
        os.kill(pid, 0)
    except ProcessLookupError:
        return False
    except PermissionError:
        pass
    return True


def acquire():
    t0 = time.time()
    told = 0
    while True:
        try:
            os.mkdir(LOCK)
            break
        except FileExistsError:
            pass
        pid = holder()
        if pid and not alive(pid):
            shutil.rmtree(LOCK, ignore_errors=True)
            continue
        if time.time() - t0 > WAIT * (told + 1):
            told += 1
            log(f"WAITING {int(time.time() - t0)}s for {pid}: {name}")
        time.sleep(0.3)
    with open(os.path.join(LOCK, "pid"), "w") as f:
        f.write(str(os.getpid()))


def tree(root):
    """CPU seconds used so far by root and everything under it, by pid."""
    out = subprocess.run(["ps", "-Ao", "pid=,ppid=,time="], capture_output=True, text=True).stdout
    kids, cpu = {}, {}
    for line in out.splitlines():
        pid, ppid, t = line.split()
        s = 0.0
        for part in t.replace("-", ":").split(":"):
            s = s * 60 + float(part)
        cpu[int(pid)] = s
        kids.setdefault(int(ppid), []).append(int(pid))
    found, todo = {}, [root]
    while todo:
        p = todo.pop()
        if p in cpu and p not in found:
            found[p] = cpu[p]
            todo += kids.get(p, [])
    return found


def printed():
    return [(s.st_size, s.st_mtime) for s in map(os.fstat, (1, 2))]


def kill(root):
    pids = list(tree(root))
    for sig in (signal.SIGTERM, signal.SIGKILL):
        for p in pids:
            try:
                os.kill(p, sig)
            except OSError:
                pass
        end = time.time() + 5
        while time.time() < end and child.poll() is None:
            time.sleep(0.1)


def watch():
    """Wait for the job; why it was killed, or None."""
    start = since = time.time()
    used, last, seen = 0.0, tree(child.pid), printed()
    while True:
        try:
            child.wait(TICK)
            return None
        except subprocess.TimeoutExpired:
            pass
        now = time.time()
        if now - start > MAX:
            return f"ran {int(now - start)}s, over HEAVY_MAX"
        cpu = tree(child.pid)
        used += sum(max(0.0, t - last.get(p, 0.0)) for p, t in cpu.items())
        last = cpu
        if printed() != seen:
            seen, since, used = printed(), now, 0.0
        elif now - since > QUIET:
            if used < 0.02 * QUIET:
                return f"hung: no output and {used:.1f}s of CPU in {int(now - since)}s"
            since, used = now, 0.0


if not cmd:
    sys.exit(__doc__)
os.makedirs(DIR, exist_ok=True)
signal.signal(signal.SIGTERM, lambda *_: sys.exit(143))
child = None
t0 = time.time()
try:
    acquire()
    waited, t0 = time.time() - t0, time.time()
    log(f"start (waited {int(waited)}s): {name}")
    child = subprocess.Popen(["nice", "-n", "10", *cmd])
    why = watch()
    if why:
        log(f"KILLED {why}: {name}")
        print(f"heavy.py: killed, {why}", file=sys.stderr, flush=True)
        kill(child.pid)
        sys.exit(124)
    log(f"end rc={child.returncode} {int(time.time() - t0)}s: {name}")
    sys.exit(child.returncode if child.returncode >= 0 else 128 - child.returncode)
finally:
    if child and child.poll() is None:
        kill(child.pid)
    if holder() == os.getpid():
        shutil.rmtree(LOCK, ignore_errors=True)
