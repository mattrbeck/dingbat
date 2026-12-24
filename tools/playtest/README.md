# playtest — cross-emulator gameplay and save-file harness

Plays a game from a recorded input timeline in dingbat and two reference
emulators, compares the screens at named checkpoints and the audio throughout,
saves in-game in each, compares the battery files, then boots every
emulator's save in every emulator.

dingbat runs four ways (five with `--emus all`), so a difference can be
pinned on one feature:

| name | BIOS | waitloop skipping |
|---|---|---|
| `dingbat` | HLE (the shipped default, no BIOS file) | on |
| `dingbat-nowl` | HLE | off |
| `dingbat-bios` | official | on |
| `dingbat-bios-nowl` | official | off (occasional: `--emus all`) |
| `dingbat-hleimg` | HLE with Nintendo's image mapped (a BIOS file installed) | on |

Waitloop skipping must change nothing: a configuration that differs from its
`-nowl` twin in a checkpoint, the audio, the battery file or a `[load]` cell
fails with `waitloop skipping changes the run`. `dingbat-bios-nowl` plays only
when asked (`--emus all`, meant for a nightly suite): it matched
`dingbat-bios` in every stored run (2,259 games to 2026-10-14), the skip has
no BIOS-specific path, and it cost a sixth of a train; `dingbat-nowl` keeps
the check on the shipped default in every run.

`dingbat-hleimg` is what a player with a BIOS file installed and the HLE on
runs: every frontend passes the file when it exists, and the SWIs the HLE
leaves to the image then run Nintendo's code. Metroid Fusion hung at boot
there and nowhere else (docs/dev/playtest-bugs.md §55, §60).

The references (`mgba`, `nba`) always run the official BIOS.

```
tools/playtest/build.sh                                  # drivers + OCR tool -> bin/
tools/playtest/playtest.py run  ~/roms/game.gba          # needs scripts/<sha1>.play
tools/playtest/playtest.py run  f3ae088181bf583e55daf962a92bb46f4f1d07b7   # by sha1
tools/playtest/playtest.py suite [emerald ...] --jobs 2  # every script (or a filter)
tools/playtest/playtest.py suite --emus all --jobs 6     # every configuration (what the nightly runs)
tools/playtest/nightly-install.sh                        # launchd: nightly.sh at 03:00 on origin/main
tools/playtest/report.py out/suites/<tag>                # findings.json: who stands alone where
```

The dingbat driver is the Rust port's (`rust/crates/dingbat-tools/src/bin/dingbat_driver.rs`),
built `cargo build --release` into `CARGO_TARGET_DIR` (default `rust/target`).

Output lands in `out/runs/<title>-<sha1>/<timestamp>/` (`latest` symlink):
`results.json`, `report.html`, `cmp/*.png` side-by-side composites, every
emulator's environment directory and battery file, `audio/*.wav` clips of
differing audio. Exit status is 0 when every dingbat variant passes. A suite
writes `out/suites/<tag>/index.json` (one row per game, logs beside it); a
second suite with the same `--tag` extends it.

The nightly runs under launchd, which macOS keeps out of `~/Documents`: with
the library there every game is an ERROR (`Operation not permitted`) until
the train's Python and `/bin/bash` get Full Disk Access, or
`PLAYTEST_LIBRARY` names a copy of the ROMs somewhere else.

## Testing a change against the corpus: the train

When several changes (or several agents) want the whole corpus, don't run a
full suite each: submit to the train, which merges every pending candidate
onto `origin/main`, plays the corpus once in the dingbat configurations and
replays the games that changed on each candidate alone to say whose change
it was (the `playtest-train` skill in `.claude/skills/` is the how-to).

```
tools/playtest/train.py submit HEAD --name what --wait   # exit 0 clean, 1 changes, 2 conflict/build
tools/playtest/train.py status                           # queue, running train, recent verdicts
tools/playtest/train.py show ID                          # a verdict / a run's report
tools/playtest/train.py show noise                       # the noise ledger, most often seen first
```

A game counts as changed when any dingbat configuration differs from the
baseline in pass/fail or in any hash: a checkpoint or its frame window, the
audio dump, the battery file, a `[load]` cell. Verdicts: fixed, regressed,
mixed, neutral (hashes moved, verdicts did not), interaction (only the
combination does it), conflict, build-failed, harness-failed (a suite in
which every game is an ERROR: nothing was compared or cached); `tests/test_train.py` covers
the comparison. State lives in `~/.cache/dingbat-train`. Whoever waits when
no train is running drives it, under a machine-wide lock that a full
`suite` also waits for (`--no-lock` to bypass; subsets never wait).

Results are stored by what they depend on, not by commit: the key is the
content of the driver's sources (`emu.DRIVER_SOURCES`), the harness and the
toolchain, and each game's row is valid for the script it played. A main
that moved only elsewhere (docs, web, the DS core, frontends) reuses its
predecessor's baseline; a combined build that lands as it was tested is the
next train's baseline already; a candidate that changes only scripts plays
only those games.

Not every cell is deterministic: OCR can come back empty under heavy load
(and until 2026-10-12 the second reference read the host clock wherever it
played live, loading dingbat's save among them). So when the combined run
changed a game in a way that could be noise -- a pass/fail flip with no
frame hash moved, or, while the references play live, a reference reading
dingbat's save -- the train plays it once more on base itself (base's
driver is cached with the baseline) before attributing. A moved dingbat
hash is never noise (the second run of base over 101-131 changed games found
none, three trains running). A cell that differs between the two runs of
base is noise: left out of every verdict, listed in the report's "Noise"
section, and counted in `noise.json` under the train home (game, config,
cell, times seen, example values). On a later train of the same base, a
combined value that base already produced is noise without a rerun; on
another base the ledger only marks a surviving change "known noisy".
Checkpoint OCR that reads no text from a picture that is not blank is read
once more before it is scored. Every reading is kept on disk by the
picture's bytes and the OCR tool (`~/.cache/dingbat-playtest/ocr`,
`PLAYTEST_OCR_CACHE=` to move it, empty to turn it off): a picture read
before is not read again, and reads the same (an empty reading of a picture
with ink is never kept).

Two pieces of the harness make it cheap: every phase keeps its whole result
(`<phase>/result.json`, hash windows included), and `run`/`suite
--refs-from` replays the references from an earlier run of the same script
instead of playing them (their output does not depend on dingbat; a
reference reading dingbat's save is replayed only when that save is
byte-identical). `build.sh [TARGET...]` builds a subset, `CARGO_TARGET_DIR=`
gives a build its own cargo target.

## Findings

`report.py` reduces a suite to findings: at each checkpoint the six emulators
fall into groups that show the same screen, and a finding is a grouping
(reported where it first appears) with the group that stands alone named as
the suspect: `dingbat`, `dingbat:hle-bios`, `dingbat:waitloop`, `mgba`,
`nba`, or `unclear`. Audio, save files and each save's readers are grouped the
same way.

## What a run checks

1. **`[new]`** — every emulator boots with no battery file, in its own
   directory (a ROM symlink plus whatever `.sav` the emulator writes beside
   it), and plays the script up to an in-game save. The emulator is then quit
   the way a user closes it, which flushes the save.
2. **Screens** — at each `checkpoint`, dingbat is classified against each
   reference (see `classify.py`): IDENTICAL, SLIP (the same frame within the
   checkpoint's hash window, offset reported), MINOR (≥98% identical pixels,
   tiny error, or a pure palette step), DIFFERENT (same layout and text,
   content differs), MAJOR, FAILED. A checkpoint where the two references
   disagree with each other at least as much is reported as not diagnostic.
   A screen drawn as fields that take turns every frame (a window repeating
   every 2-4 frames) is judged by its fields: the same fields out of phase
   are IDENTICAL with the phase as a note, and fields that differ are
   judged field by field from the shots the runner keeps of them
   (docs/dev/playtest-bugs.md §62).
3. **Save files** — size against the chip sizes named by the ROM's library ID
   string, trailers (bytes after the chip data), byte-diff ranges, and, for
   games with a decoder in `saves.py`, structural validity and the decoded
   player-chosen fields (Pokémon Gen 3: section checksums, name, gender).
4. **Cross-load** — `[load]` runs with each emulator's save seeded into each
   emulator (once per distinct save file: the dingbat configurations usually
   write identical ones). Each save is judged by its readers: dingbat
   reading a reference's save must match, at each checkpoint, a reference
   reading the same save (where the two references show it differently from
   each other and dingbat matches neither, the checkpoint is not
   diagnostic); a reference reading dingbat's save must show it as dingbat
   shows it, unless that reference does not show its own save like the
   others either. Booting must leave the battery file byte-identical.

   Each reference also plays `[load]` with no battery file
   (`load/blank-in-<ref>`): the control for whether a reader read the save at
   all. A cell that matches a reference's blank cart at a checkpoint (the
   verdicts that count as a load) shows a blank cart's screens there; one
   that matches neither reference's blank cart read the save. For a save
   that holds data:
   - a reference that shows a blank cart's screens is no witness: dingbat
     doing so fails where a reference reads the save, even when the other
     reference shows the blank cart too (`mgba save in dingbat: shows a
     blank cart's screens, as <the other reference> does, where mgba reads
     the save`).
     Columns Crown passed that way with dingbat reading no save at all
     (docs/dev/playtest-bugs.md §95, §96);
   - dingbat showing its own save as a blank cart fails where a reference
     reads that save, and, where no reader does, where a reference reads its
     own save on the same timeline: the save does not round-trip;
   - nothing changes where no reference reads the save (a game that ignores
     it at those checkpoints, or two references that both lose it), where
     dingbat shows something that is neither the save nor a blank cart (the
     references disagreeing stays not diagnostic), or where the file is
     blank. A reference that loses a save fails nothing.
5. **Audio** — every driver dumps its output (`--audio`, s16le stereo at
   32768 Hz) for the whole `[new]` run; `audio.py` compares quarter-second
   windows aligned by emulated frame (level after each emulator's own gain,
   band shape, stereo width) and counts a window against dingbat only where
   the references agree. Only features and clips of differing spans are kept.
   Every dump runs at 548.58 samples a frame (280896 cycles at 32768 Hz); one
   that does not is named in the summary and the verdict notes, since its
   windows drift against the frames (the second reference's capture lost
   0.24% until 2026-10-15: docs/dev/playtest-bugs.md, "Driv3r's audio").

## Scripts

`scripts/<rom sha1>.play` — the ROM itself is never committed; `@file` names
the file it was recorded on so `run <sha1>` can find it in the library
(`PLAYTEST_LIBRARY`, colon-separated; default `~/Documents/emu/gba` and its
`archive/roms`). The language is documented in `script.py`.

Scripts are **frozen**: a fixed input timeline (`wait`, `press`, `hold`,
`tap`, `checkpoint`) that reads no screen, so every emulator gets the same
keys on the same frames and a screen that differs at a checkpoint is a
finding. They are written by playing in a live session (below; AUTHORING.md is
the full how-to), where conditions such as `until text "CONTINUE"` or `mash A
until text "GIRL"` are resolved on the slowest emulator and recorded as frames,
the condition kept as a comment. `playtest.py freeze` converts an older
condition script the same way (`freeze_all.py` for every one), keeping the
original in `scripts/source/`.

`@status` other than `ready` (e.g. `@status wip: stuck at intro`) makes
`suite` skip the script. `@save none` marks a game with no battery save,
`@save skip: why` a script that stops before the first save (play and audio
are still compared). `@frozen` names the emulators the timeline was resolved
on.

`@known CONFIGS PROBLEM -- WHY` (any number of them) sets aside a problem
the evidence puts on the references or on nobody: CONFIGS is `*` or a comma
list of dingbat configurations, PROBLEM the start of the verdict's problem
text (`checkpoint title:`) or, after a `~`, any part of it, WHY the
docs/dev/playtest-bugs.md section. A covered problem is listed as `known` and no
longer fails its configuration; a game whose only problems are covered is
`KNOWN` in the suite, so a new failure stands out as `FAIL`. An entry that
matched nothing is reported as a note (`@known ... no longer seen`): remove
it once the game passes on its own. Reserve it for settled cases; an open
question (a cart nobody has measured) stays a FAIL.

## Writing a script: live sessions

```
playtest.py serve emerald --rom ~/roms/emerald.gba &     # all three emulators, kept running
playtest.py do emerald 'wait 900' 'press START' look
playtest.py do emerald 'until text "NEW GAME" timeout=600' 'mark menu' look
playtest.py do emerald 'rewind menu'
playtest.py do emerald log                               # the recorded script so far
playtest.py do emerald stop                              # quits emulators, keeps saves
```

`serve` runs the official-BIOS emulators (`dingbat-bios`, `mgba`, `nba`) in
lockstep: every step ends with all of them on the same frame after the same
input. `look` writes a PNG (one frame when they all agree, side by side when
not) and prints each emulator's OCR text and the guessed selected menu entry.
A step that fails on any emulator is rolled back everywhere, held keys
included (and a failure screenshot kept), so the recorded script always
reproduces the emulators' state; rewinding to a mark forgets the marks made
after it. `serve --save-dir DIR` boots each emulator with the save it wrote
itself (a stopped session's `saves/`) to develop the `[load]` section.
`saveinfo` says whether a battery file holds data. `statecheck.py` checks that
saving (and loading) a state changes nothing in any emulator.

## Writing a script: recording a human

Build the desktop app from this tree (`cargo build --profile desktop -p dingbat-desktop --bin dingbat`
in `rust/`), then:

```
playtest.py record <rom or sha1> --section new     # play to an in-game save, quit the app
playtest.py record <rom or sha1> --section load    # boots with that save: continue into the game, quit
```

Each recording gets its own directory, `out/recordings/<sha1>/<section>-<time>/`
(ROM symlink, the app's `game.sav`, `input.log`, `<section>.play`), so nothing
touches your library or normal saves; `--section load` starts from the latest
`new` recording's save. While playing: **F9** marks a screen worth checking
(it becomes a checkpoint); don't load states or rewind (the log marks the rest
unusable); fast-forward is fine. The app's RTC is frozen at the harness epoch
while recording.

Underneath, `DINGBAT_INPUT_LOG=<file>` makes the desktop app log keypad changes
per emulated frame, a framebuffer hash every 60 frames, marks, and the end
frame. `record` prints the next command when the app quits:
`playtest.py convert LOG --rom ROM --section S [--save SEED]` replays the log
headless in dingbat with the same BIOS mode and **checks every hash** (if the
replay diverges from what you saw, the script stops there and says at which
frame), then writes your inputs on exactly the frames you pressed them:
`press` / `hold` / `release` and `wait`, a checkpoint at every F9 mark, one a
minute into any unmarked stretch, and one at the end. It reads no screen text:
every emulator gets the same input timeline, so a checkpoint that differs is a
finding (an emulator that reaches a screen late has a timing difference), not
something the script should wait out. Add `@title`/`@file` and save it as
`scripts/<sha1>.play`.

## Shortening a route

```
playtest.py shorten <sha1>            # writes out/shorten/<sha1>.play and out/shorten/<sha1[:12]>/report.json
playtest.py shorten <sha1> --write    # replaces scripts/<sha1>.play
```

Replays the script in lockstep on its `@frozen` emulators plus `dingbat`
and, from a save state at each step, cuts every `wait`, `press ... after=`
and `tap` to the fewest frames that still reach the same checkpoint screen on
all of them, plus `--margin` frames (default 4, as when a script is frozen).
It also tries a press of A or START at the start of a long wait (`--skip`),
which is how an intro that a button skips gets skipped. The new route is
replayed from boot at the end: it must reach the same checkpoints and, in
`[new]`, write a save of the same size (and the same player fields, for
games with a decoder in `saves.py`). Steps after a section's last checkpoint
are left alone. A shortened checkpoint must be IDENTICAL, or SLIP or MINOR
with the same text and selected entry (a menu cursor one entry off is only a
few pixels; a blinking PRESS START can be off on the checkpoint frame). A checkpoint whose screen moved from the original route's is
printed as DRIFT with how alike its text is: a scrolled stage or a timer is
harmless, a menu on another entry is not. When the new route fails its save
check, the message names the segment before the first drift: `--keep
CHECKPOINT,...` leaves the segments up to those checkpoints uncut.

A shortened script is a new baseline for the train: the game's next train
plays it as a changed script.

## Decision models as drivers (experimental)

`decide.py` scores hosted decision models (Gemini Decision, Jev, and others
through OpenRouter) on the screens the corpus already has: `decide.py data`
replays scripts and keeps the screen before each input with the button the
script pressed; `decide.py eval --model BACKEND:MODEL` asks each model which
button to press and writes `out/decide/report.md` (agreement, latency, cost).
Keys come from `OPENROUTER_API_KEY`, `GEMINI_API_KEY`, `TYPESAFE_API_KEY`;
`--dry-run` builds the requests and sends nothing. Answers are cached by
request. `controls.json` names what each button does in play, by `@title`,
and goes in the prompt (`--no-controls` leaves it out).

`drive.py ROM --name NAME` lets a model play a game with no script to its
first save, in a lockstep session on the authoring emulators, so its steps
come out as a frozen script (`out/drive/<sha1>.play`). Code does what the
models cannot: a press or wait that changes nothing, or a press that loops
back to a screen seen three times, is rewound and the next likeliest button
tried, and so is a press after which the lead emulator ends on the same
frame it reaches with nothing pressed (an animated screen changes either
way); an unsure answer (`--escalate`) goes to a second model. Once in play
with no save, it presses each menu button in turn and reads the screen for
SAVE, keeping the menu that shows one, and gives up after `--play-budget`
steps in play (200). "In play" stands for 70 steps past the title in a
game that never reads as play, and step 60 in one with no title; play
read later does not restart the budget. Whether a game reads KEYINPUT says little: on 16
routes the games read it in 88-100% of frames, ignoring input or not, and
9 of ~1,900 presses fell where they did not (`keyreads`, trace build). Once in play
the prompt asks for a way to save (`--hint` says where, when known), and
the save counts as done when the lead emulator's battery file changes after
the title (a profile written at new game counts), even if the model missed
the screen; the route then waits until every
emulator's battery file has stopped changing (mGBA writes a Gen3 flash save
slower than dingbat). The last few sentences the game showed stay in the
prompt, since directions vanish when a text box closes. Checkpoints go
where the model says the screen is the title and the game in play (only
after the title, or after 60 steps: an intro can look like play), and after
the save. A driven route presses every ~46 frames, so `shorten` finds
little to cut in it. When the emulators' screens differ from some step to
the end, the driver says so: the route took something that varies between
emulators (Fire Red's preset names), or the references fell out of step
with dingbat, and `run` cannot compare their saves. What it cannot do yet: explore a map to reach a
story-gated save (Medabots), or find a save it is not told about (Monster
Rancher Advance). Run `playtest.py shorten` and `run` on what it writes.

`drive_batch.py run LIST.tsv --floor 10` drives a list of games in order,
vets each route with `run`, and starts none once the OpenRouter balance is
under the floor; `drive_batch.py adopt LIST.tsv` copies the routes that
passed into `scripts/`, each with a line on how the emulators' saves and
screens compare. A FAIL wants a look at the pictures and the battery files
before it is called a bug (docs/dev/playtest-bugs.md §108). In December 2026
the shell version of it went through the 403 USA games that save and had no script: 207 routes,
under $0.04 a game. A hint on where to save (16 tries, all on games that had
failed without one) rescued five: two Mega Man Battle Networks, both Robopon
2s and Sim City 2000. Nine games
saved and were not found again by `[load]` within its 200 steps.

## Game list

`games.json` is the target list: the popular library plus carts whose save
hardware is ambiguous or unusual (several or no library ID strings, 4Kbit vs
64Kbit EEPROM, RTC, tilt/solar sensors), each with its SHA-1 and the ID strings
found in the ROM.

## Pieces

| file | role |
|---|---|
| `drivers/*` | persistent headless driver per emulator, one line protocol (below) |
| `screenread.swift` | macOS Vision OCR over a PPM frame (`--serve` for a persistent process) |
| `screen.py` | OCR client + selected-entry heuristics (cursor glyph, cursor ink, highlighted box) |
| `script.py` / `runner.py` | script language and executor |
| `session.py` | live exploration daemon |
| `classify.py` / `img.py` | checkpoint verdicts, frame metrics, PNG composites |
| `saves.py` | battery-file description, comparison, game decoders |
| `pipeline.py` | `run`: the whole flow and report |
| `library.py` | ROM lookup by SHA-1 |
| `freeze.py` / `freeze_all.py` | condition script -> frozen input timeline |
| `shorten.py` | `shorten`: the same route in fewer frames (`tests/test_shorten.py`) |
| `decide.py` | decision models scored against the corpus's own inputs (`tests/test_shorten.py`) |
| `drive.py` / `controls.json` | a decision model plays an unscripted game to a save, recorded as a script; each game's buttons in play |
| `drive_batch.py` | `drive.py` over a list of games down to a spending floor, each route vetted; adopts the ones that pass (`tests/test_drive_batch.py`) |
| `audio.py` | audio features, comparison, WAV clips |
| `report.py` | suite -> findings (who stands alone at each difference) |
| `divergences.py` | suite -> every frame, load, save and harness difference with a triage tier (S1 act ... S4 noted, R reference-side) from who stands alone, how big, and whether it lasts; `--prev` marks what is new (`tests/test_divergences.py`) |
| `train.py` | the test train: batched corpus runs with per-candidate attribution (`tests/test_train.py`) |
| `hlecmp.py` | every script's `[new]` timeline in two dingbat configurations (`dingbat` and `dingbat-bios` by default), every frame's hash compared: where the HLE BIOS first draws what the official one does not |
| `statecheck.py` | save-state round-trip check per emulator |
| `bootsweep.py` | the library with no input: frames dingbat draws that no reference does |
| `inputsweep.py` | the library with START/A on a beat: crashes, hangs, blank screens, silence, a CPU off the rails |

## Library sweeps

`inputsweep.py sweep --list roms.json --jobs 5 --tag NAME` plays each ROM
(a JSON list of library file names) for 3000 frames in dingbat and mGBA:
nothing for 300 frames, then START and A alternately once a second, which
gets most games past the title into a menu or the first level. Each game
gets every frame's hash, five screenshots, the audio level per second and
the battery file, and is flagged only for gross failures against the
reference (`hang`, `blank`, `few` distinct frames, `silent`, `crash`, a save
unwritten or of another size). With `PLAYTEST_DINGBAT_DRIVER=bin/dingbat_driver_trace`
it also flags `wild-pc`: an instruction executed where no code lives.
`recheck --tag NAME --emus dingbat-bios,nba` runs the flagged games again in
more emulators (results merge per game); `report --tag NAME` lists them and
writes `out/inputsweep/NAME/games/<title>/compare.png`. Timing slips fork a
game's path (an emulator a frame behind takes a press on another screen), so
a flag is a lead for the screenshots, not a verdict.

## Driver protocol

Each driver is started as `<driver> <rom> <bios.bin|hle> [--run-bios] [--rtc EPOCH] [--audio PATH]`
(dingbat also `--no-waitloop`, `--mp2k-hle` for the apps' Enhanced audio setting,
`--no-fifo-interp` for the raw FIFO latches), prints `ready ...`, then answers one line per
command with `ok [...]` or `err ...`:

| command | effect |
|---|---|
| `keys MASK` | set held keys; bits in KEYINPUT order A B SELECT START RIGHT LEFT UP DOWN R L |
| `run N` | run N frames; replies with the frame count |
| `runhash N` | run N frames; replies with each frame's framebuffer hash |
| `hash` | FNV-1a of the 15-bit framebuffer (identical frames hash identically in every driver) |
| `shot PATH` | write the framebuffer as a binary PPM |
| `state_save PATH` / `state_load PATH` | emulator-native save state |
| `savedata PATH` / `flush` | where supported (not the second reference) |
| `peek ADDR LEN` | LEN bytes as hex: any address (dingbat, mGBA); work RAM, IWRAM and I/O only (the second reference, through its save-state copy and I/O peek calls) |
| `rtc_get` | read the cartridge RTC over the GPIO port as a game does: DATE_TIME register bytes and the status byte, hex (dingbat, mGBA) |
| `rtc_set YYMMDDWWHHMMSS` | DATE_TIME write of those register bytes (dingbat, mGBA — mGBA ignores clock writes) |
| `poke8 ADDR VAL` | bus write, e.g. a flash command that dirties the save (mGBA) |
| `motion GYRO TILTX TILTY` | hold the cart's motion sensors until the next `motion`: gyro rate and tilt, -1..1 each in dingbat's frontend units (gpio.rs `gyro_z`, CW positive; bus.rs `tilt_in_x/y`). The mGBA driver scales them into its rotation source so the game's own reading moves by the same amount from rest as in dingbat: gyro `0x1918` per unit, tilt `0xE0` per unit (measured on WarioWare: Twisted! and Yoshi Topsy-Turvy; mGBA's resting readings differ, and both games calibrate at boot). dingbat, mGBA; the second reference's API has no motion input, so `emu.py` sends it nothing there and marks the run `motion_ignored` |
| `chmask N` | output-only channel mutes, bits 0-3 PSG 1-4, 4 FIFO A, 5 FIFO B, a set bit plays (dingbat: `APU.channel_mask`; mGBA: its public `enableAudioChannel`); the frames are unaffected |
| `apulog PATH` / `apulog off` | log every byte written to 0x04000060-0x0400008F as `FRAME CYCLE_IN_FRAME ADDR VALUE` (dingbat: `bin/dingbat_driver_trace`, built with the core's passive `biosdrvtrace` I/O hook by `build.sh dingbat_driver_trace`, selected with `PLAYTEST_DINGBAT_DRIVER`; mGBA: the CPU's stores, wrapped) |
| `trace N PATH` | N single instruction steps, one line each to PATH: `PC CYCLES VCOUNT T/A` (r15 before the step, master-clock cycles it took), `FRAME` at each frame end (dingbat, mGBA). N <= 0 appends to PATH and stops after -N frame ends, so a caller can trace frame by frame with each frame's keys. dingbat's r15 leads the instruction by 4 (Thumb), mGBA's by 2; dingbat adds the absolute cycle the step started on and `R` on a step that only paid a parked HLE BIOS routine's remainder |
| `rundigest N` | run N frames; per frame `FBHASH:COUNT:PCHASH:TIMEHASH` over the instructions run outside the BIOS (how many, which PCs, which PCs on which cycle of the frame): two configurations agree on all four while their game code runs identically (dingbat: `bin/dingbat_driver_trace`) |
| `runto PC` | step until r15 == PC; replies r0..r15 (dingbat) |
| `runwild F` / `runpc F LO HI` / `runpct F LO HI` / `watchw F ADDR` | step for up to F frames until the CPU executes where no code lives / the PC is in [LO, HI) (`runpct`: in Thumb state) / the word at ADDR changes; replies `hit` or `none`, the frame, the last 48 jumps as `FROM>TO` with T/A and r13, then r0..r15 (dingbat) |
| `cpu` | `HALTED STOPPED PC`: whether the CPU sits in Halt or Stop (SWI 2/3) and r15; a game asleep in Stop mode waits for its wake keys (dingbat) |
| `pcwatch on` / `pcwatch` | count instructions executed where no code lives (above the BIOS, I/O, the save chip, above the address space); replies `COUNT FIRST_PC FIRST_FRAME` (dingbat trace build) |
| `keyreads on` / `keyreads` | reads of KEYINPUT since the last report: `READS FRAMES LAST_FRAME` (frames with a read; the last one, -1 for none yet) (dingbat trace build) |
| `pft PC N PATH` | run to r15 == PC, then N steps with the prefetch log to PATH (the Rust driver has no prefetch log: it answers `err`) |
| `quit` | flush the battery file and exit |

A frame ends at the V-blank start (VCOUNT 160) in every driver. The second
reference's core presents its picture at the end of the V-blank (line 227 to
0) and double-buffers, so its driver runs whole lines to 159, then 4-cycle
steps until VCOUNT reads 160 or more, and takes the picture from the buffer
being drawn, which by then holds the frame. (A DMA started on line 159 runs
past 160 in one step; waiting for exactly 160 ran a second frame into that
one: §83, "Mega Man Battle Network 2".) Its frames used to be `kCyclesPerFrame` cycles a call,
ending at a drifting line before 160 with the previous frame's picture
(docs/dev/playtest-bugs.md §65).

Its frames now line up with the other two. The core runs a DMA burst
whole, so a burst across line 160 used to make one harness frame of two or
three V-blanks. Super Mario Advance 3's crt0 clears EWRAM with one 1.6-frame
DMA, and many boots do the same. The driver now counts the presentations a
frame ran through, and ends the next frames at once, one per V-blank start
the frame swallowed (docs/dev/playtest-bugs.md §82, "Super Mario Advance 3: 1-1
after a soft reset"). Donkey Kong Country's boot still leads by one frame
of its own (§65).

`peek` in dingbat is untimed (it used to charge wait states, so peeking every
frame moved the game's own timing); the second reference's leaves its audio
byte-identical with a peek every frame. Comparing two emulators' instruction
traces of the same code is how docs/dev/playtest-bugs.md section 29 found
which loops cost what.

`rtc_crosscheck.py [rom]` uses these to prove the battery-save RTC trailer
carries a cart clock between dingbat and mGBA in both directions, on frozen
and wall clocks (see `rust/crates/dingbat-core/src/gba/rtc_calendar.rs` for the format).

Every driver skips the BIOS intro by default, so frame 0 is the first game
frame everywhere. Drivers run with `TZ=UTC`; the RTC is frozen at the script's
`@rtc` epoch in all three (the second reference has no clock setting: its
driver answers the core's `time()` calls with the epoch). Game-set clocks
still differ: mGBA ignores clock writes.
