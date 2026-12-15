---
name: playtest-train
description: Validate a dingbat core change against the 135-game playtest corpus (tools/playtest) through the shared test train instead of a private full suite -- especially when other agents are also testing. Use before landing any change to rust/crates/dingbat-core or the playtest harness that could move a game's screens, audio or saves, and whenever you would otherwise run `playtest.py suite` over the whole corpus.
---

# The playtest train

A full playtest suite is 164 frozen-input game scripts in six emulator
configurations: 40-60 minutes at `--jobs 6`, and the whole machine. Several
agents each running one at once thrash it and all of them crawl. The train
runs the corpus **once** for everyone: every pending candidate is merged onto
one build, the four dingbat configurations play every game (the two
reference emulators are replayed from the cached baseline, not played), and
only the games that changed are replayed on each candidate alone to say
whose change it was.

Tool: `tools/playtest/train.py` (run from any checkout of the repo; state is
shared in `~/.cache/dingbat-train`).

## When to use what

| situation | do |
|---|---|
| iterating on one game or a handful | `playtest.py run <sha1>` or `playtest.py suite <filters...> --jobs 2` -- a subset is fine any time |
| "does my change move anything in the corpus?" | **the train** |
| before handing a core change to the lander | **the train** |
| a change touching only docs, web, other tools | nothing: the train would mark it `skipped` anyway |

**Never launch your own whole-corpus `playtest.py suite` while a train
exists or other agents are testing.** A full suite now waits for the train's
machine lock anyway (`--no-lock` exists for the lander's deliberate use, not
for yours).

## Before the train: CI's own tests

The train covers games, not unit tests. Run the steps of rust.yml's tests
job, each a subcommand of `rust/tools/ci.sh`, so the list cannot drift:

    rust/tools/ci.sh build && rust/tools/ci.sh core && rust/tools/ci.sh unit --extra \
      && rust/tools/ci.sh link && rust/tools/ci.sh suite && rust/tools/ci.sh cli && rust/tools/ci.sh refs check

A hand-picked gate list misses steps: the stub-BIOS commit (df656c3e)
passed build, runner, cycle laws and the corpus and still failed CI's OBJ-list
fuzz, which no gate list named. `suite` compares in a scratch directory and
leaves `tests/results*.md` alone.

## Submitting

Commit your change first (the train tests commits, not working trees). It
must be a commit on top of some `main`; the train merges `merge-base..ref`
onto the current `origin/main`.

```
python3 tools/playtest/train.py submit HEAD --name "eeprom 8k keep" --wait
```

`--wait` blocks until your verdict exists and exits **0** clean, **1**
changes found (printed), **2** could not merge or build. Nobody needs to
start a daemon: whoever is waiting when no train is running takes the lock
and drives the train for everyone in the queue. Run it in the background and
check on it rather than sleeping in a loop:

```
python3 tools/playtest/train.py submit HEAD --name X --wait > train-X.log 2>&1 &
python3 tools/playtest/train.py status       # queue, running train, stage, games done
python3 tools/playtest/train.py show <id>    # a verdict again (any part of the id)
```

A train takes about as long as one dingbat-only suite (roughly two thirds of
a full one) plus a few minutes per candidate when games changed. Results
are stored by content (the GBA core, the driver, the harness, each game's
script), not by commit: a new `origin/main` that only moved elsewhere, or
that is a candidate landed as it was tested, needs no new baseline; a
candidate that changes only scripts plays only those games; a resubmission
of the same change plays nothing. Don't resubmit while waiting: a new
submission is a new candidate.

## Reading a verdict

Every game is compared with the baseline per dingbat configuration on
pass/fail **and every hash**: each checkpoint frame and its hash window, the
`[new]` audio dump, the battery file, every `[load]` cell the configuration
writes or reads. A pixel moving at a checkpoint is a change even if nothing
flips.

| verdict / entry | meaning | you |
|---|---|---|
| `clean` | no game differs from the baseline in any hash | done |
| `skipped` | touches nothing the corpus builds from | done |
| `landed` | already in `origin/main` | done |
| **fixed** | a configuration went FAIL -> PASS | check it is the game you meant; cite it in the commit |
| **regressed** | PASS -> FAIL | yours until shown otherwise: open the runs it lists (`report.html` in each) |
| **mixed** | fixed in one configuration, regressed in another | as regressed |
| **neutral** | same pass/fail, different pixels/audio/save | explain it: an expected timing shift, or a hidden regression the verdicts did not catch |
| **interaction** | a change no candidate makes alone, or two candidates changing the same hash differently | tell the lander; rerun alone after the other lands |
| `conflict` | does not merge onto `origin/main` | rebase and resubmit |
| deferred | conflicts with an earlier candidate in the same train | nothing: it rides the next train first |
| `build-failed` | does not build on `origin/main` | fix and resubmit |
| `harness-failed` | a suite played no game: every row an ERROR, or no rows (the note has the first game's last log line: a ROM directory this process cannot read, a Python without numpy) | fix the machine, not the change; resubmit. Nothing was cached |
| noise | a cell that differs between two runs of base itself (or matches a value an earlier run of this base produced): listed, never attributed, never makes a verdict `changed` | nothing; a cell that keeps coming back is a harness or reference flake worth a look |

The report (`~/.cache/dingbat-train/runs/<run>/report.md`) lists, per
changed game, the baseline run, the combined run and your candidate's own
run directories: compare their `report.html` and `cmp/*.png`. Fixed games
show the problems they had; regressed ones the problems they have now.

Before attribution, the games whose change could be noise (a pass/fail flip
with no frame hash moved; while references play live, a reference reading
a save) are played once more on base itself -- a moved dingbat hash never
is. Whatever differs between the cached baseline and that second run of
base is the base's own nondeterminism -- typically the second reference
reading the host clock in a `[load]` cell it plays live, or OCR coming back
empty under load (a pass/fail flip with every frame hash identical, marked
"OCR only"). Those cells are taken out of every candidate's diff and shown
as `noise <game>: ... differs between two runs of the base; not attributed`.
Each one is counted in the noise ledger (`noise.json` in the train home):
`train.py status` lists the chronic ones, `train.py show noise` all of them.
On a later train of the same base, a combined value that base already
produced counts as unchanged without a rerun; a change that survives on a
cell seen noisy before is marked `known noisy` in the report -- still yours
to explain, but look at the ledger first. A train where nothing changed
does no rerun.

Caveat: a game identical on the combined build is taken as identical on
every candidate (frozen inputs, deterministic core). Two changes that exactly
cancel would hide each other; that is the only blind spot.

## What the lander does with it

The orchestrating session lands candidates whose verdicts are `clean`, or
whose fixed/neutral changes are the intended ones, rebased onto `main` in
the order the train merged them. Regressions and interactions go back to
their agents (or wait for the other candidate to land, then rerun alone).
After landing, the next train's baseline is the new `origin/main`. The
lander may run `train.py baseline` after a landing to have it ready.

## Commands the lander also uses

```
python3 tools/playtest/train.py run                    # drive trains until the queue is empty
python3 tools/playtest/train.py baseline               # refresh the baseline of origin/main now
python3 tools/playtest/train.py baseline --commit X --suite out/suites/TAG   # adopt an existing suite
python3 tools/playtest/train.py run --only emerald kirby --jobs 2            # a subset train (testing)
```
