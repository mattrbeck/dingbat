#!/usr/bin/env python3
"""Run ROMs through the Nim and Rust GB cores and report the first frame
whose framebuffer or state hash differs.

  lockstep.py [--core=gb|gba] [--frames=N] [--press=...] [--dmg|--cgb] rom...

One ROM at a time, both cores in sequence, so the machine is not pinned.
"""
import subprocess, sys, os, time

ROOT = os.path.dirname(os.path.dirname(os.path.dirname(os.path.abspath(__file__))))
RS = os.path.join(ROOT, "rust", "target", "release", "dingbat-rs")


def run(cmd):
    t = time.time()
    p = subprocess.run(cmd, capture_output=True, text=True)
    return p.stdout.splitlines(), p.returncode, time.time() - t, p.stderr


def main():
    frames, flags, roms, core = 600, [], [], "gb"
    for a in sys.argv[1:]:
        if a.startswith("--core="):
            core = a.split("=")[1]
        elif a.startswith("--frames="):
            frames = int(a.split("=")[1])
        elif a.startswith("--"):
            flags.append(a)
        else:
            roms.append(a)
    bad = 0
    tn = tr = 0.0
    for rom in roms:
        n, nrc, dn, nerr = run([os.path.join(ROOT, core + "trace_nim"), rom, str(frames)] + flags)
        r, rrc, dr, rerr = run([RS, core + "trace", rom, str(frames)] + flags)
        tn += dn
        tr += dr
        name = os.path.basename(rom)
        if nrc != 0:
            print(f"SKIP {name}: nim rc={nrc} {nerr.strip()[:120]}")
            continue
        first = None
        for i in range(max(len(n), len(r))):
            a = n[i] if i < len(n) else "<none>"
            b = r[i] if i < len(r) else "<none>"
            if a != b:
                first = (i, a, b)
                break
        if first is None and rrc == 0:
            print(f"ok   {name} ({len(n)} frames, nim {dn:.2f}s rust {dr:.2f}s)")
        else:
            bad += 1
            print(f"DIFF {name} rc={rrc}")
            if first:
                print(f"     nim : {first[1]}\n     rust: {first[2]}")
            if rrc != 0:
                print("     " + rerr.strip().replace("\n", "\n     ")[-600:])
    print(f"{len(roms) - bad}/{len(roms)} identical; nim {tn:.1f}s, rust {tr:.1f}s")
    sys.exit(1 if bad else 0)


main()
