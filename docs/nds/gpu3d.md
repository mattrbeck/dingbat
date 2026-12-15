# DS 3D on the host GPU

The DS's 3D drawn by the host's GPU, at 1x or HD (docs/nds/hd3d.md): in
the web app by WebGL2 (`web/nds/gpu3d.js`, Settings > Nintendo DS > "3D
drawn by", Automatic by default), in the iOS app by Metal
(`ios/Dingbat/Sources/NdsGpu3d.swift`, the same setting there;
[Metal](#metal-the-ios-app)). The picture matches the software
renderer **dot for dot** (both screens,
display capture included, at 1x-4x), and the machine is the same as
without it.

## Where it stands

- **The setting**, Settings > Nintendo DS > "3D drawn by": *Automatic*
  (the default), *Graphics card*, *Processor*. Automatic uses the GPU
  where a probe, run once when the GPU is first wanted, finds WebGL2,
  textures 4096 high (the polygon bins), every pass's shaders compiling
  and a hardware GPU (`failIfMajorPerformanceCaveat` and the renderer's
  name: SwiftShader and the like are slower than the core). Graphics
  card skips the hardware test. A line under the choice says what draws
  the 3D here and why. A failure while drawing hands the 3D back to the
  core for the session. It stands down with run-ahead. `?gpu3d=1` / `0`
  (or `localStorage` "nds-gpu3d", or `ndsGpu3d(true / false / null)` in
  the console) overrides the setting. With Processor, the core and the
  page do exactly what they did without it (same host instructions
  within 0.01 %, same states). (`index.js ndsGpuProbeRun`,
  `ndsGpuChoice`, `ndsGpuStatus`.) Checked: Chromium on ANGLE Metal and
  WebKit pick the GPU, Chromium on SwiftShader declines it.
- **What it does per frame**, decided at line 0, where the DS fixes
  whether the frame captures:
  - no capture: the GPU draws the 3D alone and the CPU only works out
    the line budget (*the skip*, on with the flag; `?gpu3d-skip=0`
    turns it off);
  - capture (or a rewind snapshot's frame): the CPU draws the exact 3D
    the machine needs; at 1x its screens are shown and the GPU sits the
    frame out (*the handback*), at 2x-4x the GPU draws the HD picture.
- **Cost**, CPU work against the GPU off (ndsrun, rewind off):
  SoulSilver walking -15.9 %, GS field -9.9 %, GS title (captures every
  frame) +0.2 %. The floor, no 1x rasteriser at all, is -16.8 % /
  -11.6 %. With rewind on, as the apps have it, every snapshot frame (one
  in ten) is drawn whole too and the saving is smaller: about -7 % /
  -5.5 % / +0.3 % (measured on the iOS library, [Metal](#metal-the-ios-app)).
- **Speed** on an M2, uncapped: GS field 86.6 fps CPU only, 94.7 on
  the GPU at 1x, 94.5 at 4x; GS at 4x paced is full speed (software 4x:
  20-37 fps).
- **Checked**: the 263-ROM sweep from power-on at 1x/2x/4x
  (`tools/gpu3d/sweep.mjs`: every run identical, apart from an
  occasional one-frame difference that the two cores' host clocks cause
  and a re-run clears), the live app check
  (`tools/gpu3d/live.mjs`), the dump harness (`tools/gpu3d/run.mjs`),
  `rust/crates/dingbat-tests/src/bin/nds_3d_test.rs`.
- **Still open**: the web's GPU path measured on phones; run-ahead.
  `nds/gpu3d.js` is cached on first fetch as the DS core is (sw.js),
  and minified on deploy. The iOS app's Metal port, its checks and its
  numbers: [Metal](#metal-the-ios-app).

The rest of this page is the design and how it got here, in order:
the export, the GPU renderer, the skip, the trimmed handoff (step 3),
the handback (step 4), and what reads a display capture.

## The question, answered

- **Was any DS 3D drawn on the host GPU?** No. The 1x renderer
  (`gpu3d/render.rs`) and HD (the same code as `RendererOf[S]`) are both
  software. The only GPU work on DS frames was the presenter's output
  filters.
- **Moving the 1x renderer to the GPU by reading its frame back is not
  worth it.** Capture needs the dots on the CPU the moment the frame
  starts, and WebGL2 read-backs stall.
- **Leaving it out is (the skip, below).** Display capture is the only
  thing on the machine that reads the 3D dots, and the DS decides at
  line 0 whether a frame captures. A frame that does not is drawn by the
  GPU alone; the CPU walks its polygons' spans for the line budget only.
  The machine is unchanged, and the GPU path then runs 9-13 % *under*
  the CPU-only 1x where nothing captures.
- **Doing only HD on the GPU** ("just the upscaling") is where the cost
  is.
  - HD's extra is 78-92 % rasteriser. In the browser:

    | | GS field | GS title |
    |---|---|---|
    | 1x | 11.4 ms a frame | |
    | software 4x | 26.5 ms a frame | 48-50 ms a frame |

  - With the 1x machine exactly as it is and the GPU drawing HD, the CPU
    pays only for exporting the scene. That costs 0-6 % (below).
  - Golden Sun at 4x goes from 20-37 fps to full speed on an M2.
- **Tradeoffs**:
  - It needs WebGL2 and a GPU with headroom: about 2-11 ms of GPU time a
    frame at 4x on an M2.
  - It is one more renderer to keep in step with `render.rs`.
  - It is not used with run-ahead (below).
  - Nothing is lost in the picture: it is the software HD's, dot for dot.

## How it works

The core stays the machine. Each frame it exports what a renderer
outside it needs (display only, never in a save state; with the export
off it does nothing):

- **The scene**, from `gpu3d/gpuexport.rs` and `Gpu3d.export_gpu`, at
  each real render:
  - the polygons in the rasteriser's drawing order;
  - each vertex with its sub-dot screen position (`hpos`, as HD keeps
    it), depth, w, colour and texcoords;
  - the render registers, DISP3DCNT and the swap parameter;
  - the texture and palette slots as flat images (512 KB + 96 KB),
    rebuilt only when `vram.tex_gen` moves.
- **Engine A's composite planes**, from `engine2d.gpu_paint_line` and
  `gpu.gpu_line`, for each line whose composite holds 3D:
  - per dot, what `hd_dot` reads: the top and second layer under an
    opaque 3D pixel, their layer numbers, the window mask and the OBJ
    flags;
  - the dot as it is with a transparent 3D pixel, and the 1x dot;
  - per line, the blend settings, master brightness and BG0HOFS.

  None of it depends on the 3D line's values, so a line whose 2D inputs
  (the line cache's key and VRAM count) are unchanged keeps its planes
  (`gp_valid`).
- **Display capture's inputs**, from `gpu.gpu_valid`, before capture
  writes the line:
  - VRAM display's and source B's halfwords;
  - whether a capture's HD copy still stands for each (the `cap_1x` rule
    HD uses);
  - DISPCAPCNT and the display bank.

`web/nds/gpu3d.js` (`NdsGpu3d`) draws from that in the presenter's
WebGL2 context:

1. **Rows pass.** One fragment per (polygon, row): `draw_polygon`'s row
   setup.
   - This covers the two edge chains from the top vertex, swapped rows,
     x-major runs, the fill and wire-frame rules, the span ends'
     attributes (`edge_end`) and the AA data per edge.
   - It is written as 5 RGBA32I texels: which dots of the row are left
     edge dots, which are between and which are right edge dots, and
     how each is plotted.
2. **Dot pass.** One fragment per HD dot.
   - The dot walks the polygons binned to its 32x8 tile, in the
     hardware's drawing order.
   - For each polygon it reads that row's record and applies `plot_k`'s
     rules to the dot's state. The state is colour, depth, opaque and
     translucent IDs, flags, AA coverage and the layer behind, and it
     lives in registers.
   - So the parts a triangle rasteriser cannot keep are the
     hardware's:
     - the translucent-ID rule;
     - blending over a transparent rear plane;
     - shadow volume stencils;
     - the depth-equal tolerance;
     - the edge-marking overlap rule;
     - the AA layer behind.

     Polygons are interpolated along edges and spans as on the DS, not
     split into triangles. Texels are decoded in the shader from the slot
     images, all seven formats.
3. **Post pass.** Anti-aliasing, then edge marking (4 neighbours'
   IDs and depths), then fog. The result is the core's pixel format.
4. **Composite.** Both screens at k:
   - engine A's 3D lines take `hd_dot` / `effect_dot` / `bright_dot`
     per HD dot;
   - VRAM display reads the banks' HD copies where valid;
   - everything else is the 1x screens' dot.
5. **Capture.** The captured halfwords' HD sub-dots go into the
   destination bank's HD copy (two textures, swapped), from the HD
   composite or 3D and source B as `hd_line` does.

## The skip: the CPU's 3D left out

The export above leaves the CPU drawing every frame's 3D at 1x, as
without the GPU, so at 1x the GPU path can only cost more. But the 3D
dots have four readers, and only one is the machine's:

| Reader | Needs |
|---|---|
| the screen | display only: the GPU draws it |
| display capture to VRAM | every dot, exactly (machine state) |
| RDLINES_COUNT, DISP3DCNT.12 | each line's cost: polygon spans, no dots |
| save states | nothing at a frame boundary (`dead_3d_frame`: zeros) |

Capture runs for a whole frame or not at all: `Gpu.start_line` latches
DISPCAPCNT's enable at line 0 (`capturing`). So the skip
(`Gpu3d.gpu_skip`, `nds.set_gpu_skip`, `--gpu-skip`, on in the web app
with the GPU path) decides per frame, exactly:

- At line 0, `px_need` = the frame captures (or the frontend wants the
  1x screens whole: `want_dots`, for a rewind snapshot: every snapshot
  frame, `rewind.rs push_next`, since a rewind hold or a scrub shows the
  snapshot's own screens and thumbnail). Until then it
  is true, so a render in V-blank (a render-register write while lines
  are due) draws as before.
- A render that needs no dots runs `render.render_costs` instead of
  `render_frame`: `draw_polygon[1, false]` walks each polygon's rows and
  spans and charges them (`charge`) without plotting or decoding
  texels. The line costs, RDLINES and the underflow flag come out as a
  full render's (`rust/crates/dingbat-tests/src/bin/nds_3d_test.rs` checks every scene).
- The display's 3D line is not pulled (`touch_line`: the render
  happens on time, for the costs and the export, no dots copied).
  Engine A composites with an all-transparent 3D line (`gpu.none3d`).
- Frame reuse needs the dots when this render does (`px_ok`); a state
  taken mid-frame (debugger only) draws a skipped render's dots first
  (`settle_dots`).

What this leaves:

- **The machine is the same.** Every state field matches the skip off,
  in SoulSilver, the GS field and the GS title (sampled at 9 frames),
  except two display copies the state holds: the last picture of each
  screen (`Gpu.top` / `bottom`) and the 3D line buffer, which lack the
  3D in skipped frames. Both apps put the GPU's screens into the core's
  before taking a state (`nds_put_screens` / `dingbat_nds_put_screens`:
  display output only, nothing on the machine reads them), so their
  states show the 3D on a load while paused; one written by ndsrun with
  the skip on shows the picture without it until its next frame.
- **The core's own 1x screens lack the 3D** in skipped frames. The apps
  take their pictures (library, paused hero, state-slot thumbnail,
  screenshot, Report a Bug) from the GPU's screens instead (the web's
  `ndsGpuRgba`, the iOS app's `GameRenderer.syncNdsScreens`). Rewind
  snapshots are taken by the core, so every snapshot frame is drawn
  whole (`want_dots`, one frame in REWIND_INTERVAL = 10, ~6 a second).
- **After a state load or a rewind**, until a frame runs, the GPU's last
  picture is of another moment: both presenters show the core's screens
  then (`nds_gpu_current` / `dingbat_nds_gpu_current`, 0 also for a
  switched-off DS and when the export was just turned on).
- **Games that capture every frame gain nothing**: GS's title.

**Step 2, the planes in one pass.** `gpu_paint_line` drew engine A's
line twice more for the planes: with a transparent 3D layer
(`render_hd_sub`) and with an opaque one (`hd_prepare`). In a skipped
frame the line itself was drawn with a transparent 3D layer, so its
`gfx` and `line` are the first of those (`clear3d`). The line cache
also reuses such lines now that the 3D's values are not in them; it
does so only when the line's planes are kept too, since a reused line
leaves no layer scratch to make planes from (`gp_on`).

**Step 3, the handoff trimmed.**

- *The cost pass on a bound.* RDLINES and the underflow flag (sticky:
  every frame's counts) only fall as line costs rise (`budget`: a line
  finishes no sooner). `render.cost_bound` charges every polygon on
  every row between its top and bottom vertices with its vertices' x
  range plus a dot each side, one pass over the vertices and no edge
  walked; it is at least each line's cost (`rust/crates/dingbat-tests/src/bin/nds_3d_test.rs`,
  every scene). When it already leaves the cache full and no underflow
  (`costs_fit`), so do the exact costs, and `render_costs` does not run;
  otherwise it does. That settles 85 % of SoulSilver's skipped renders
  and 96 % of the GS field's. `-d:nds_cost_check` runs both and asserts
  RDLINES and the flag agree.
- *The capture inputs only where they are read.* `gpu_valid` (and
  `hd_pre` before it) made `gpu_plane2` on every line; the GPU reads it
  only on lines captured or shown from VRAM, so it runs on those alone.
- *Only changed rows uploaded.* The core stamps each row of the planes
  with the export epoch it was written at (`gpu_row_at`, `gpu_row2_at`;
  `gpu_epoch` counts frames exported by any core and never goes back),
  and the page uploads only the rows stamped since its last upload
  (`NdsGpu3d.planeRows`). Lines whose planes the line cache kept, and
  `gpu_plane2` outside captures, are not sent again.
- *An unchanged scene not drawn again.* A frame that reused the last
  render exports the same scene and gen (`scene_serial`, unique across
  cores), so the page skips binning, uploads and the 3D passes and
  composites over the `out3d` it has (not after late parts, which leave
  it mixed).

**Step 4, the handback.** A frame that captures (or a rewind snapshot
frame) has its 3D drawn on the CPU all the same, and at 1x the CPU's
screens are then the exact picture: the GPU drawing it again was the
GS title's whole cost (+5.8 %). With the handback on (`gpu_handback`,
`nds.set_gpu_handback`, `--gpu-handback`; the page turns it on with
the skip when the GPU draws at 1x), line 0 also decides `gpu_cpu`:
the frame needs its dots (`px_need`), or the skip is off. Such a frame
exports nothing:

- no planes, no capture inputs (`gpu_valid`), and every line's info
  words 0, so the GPU's composite passes the 1x screens through and
  runs no capture;
- its captures clear their `cap_1x` marks, so no copy of the GPU's
  stands in for a bank the CPU wrote;
- no scene (`Gpu3d.gpu_idle`): the next export is a full one
  (`gpu_owed`), since a reused render would otherwise send the scene
  from before;
- `gpu_frame_cpu` (`nds_gpu_frame_cpu`) tells the page, which skips
  the 3D passes for it.

The next frame that captures nothing goes back to the GPU by itself:
plane rows kept by the line cache are still right (their key is the
2D inputs alone), and those whose inputs changed are drawn again. No
guess is made in either direction: line 0 knows. At 2x-4x the handback
stays off, as the GPU is the only HD picture.

`render.rs`'s 64-bit arithmetic fits GLSL ES 3.00's 32-bit integers
exactly:

- `floor(a + (b - a) n / d)` is split as q / r.
- The edge slope's product stays under 2^29.
- `pfac` is a float estimate corrected exactly on two words.
- Depth, w and AA heights use a 32x32 -> 64 multiply on 16-bit limbs.
- The x-major AA step is `(dy * 1024 - 1) div |dx|`.

## Checked

- **Dumps.** `ndsrun --gpu-dump DIR@F,.. --hd K` writes the export with
  the software HD output beside it. `node tools/gpu3d/run.mjs DIR` draws
  each frame with gpu3d.js and compares.
  - The material: SoulSilver New Bark Town, Golden Sun's first field, and
    GS's title (dual-screen 3D: each screen alternately rendered,
    captured to bank D and shown by VRAM display), in runs of
    consecutive frames from a state.
  - Results:
    - 54 frames at 2x, 3x and 4x: every 3D frame and every screen
      identical.
    - Chromium (ANGLE Metal) and WebKit (Apple GPU) alike.
- **Live, in the app.** `node tools/gpu3d/live.mjs ROM STATE` loads a
  game and a state in headless Chromium, turns the core's software HD
  and the GPU path on at the same frame, and compares every frame's HD
  screens. Results: 120 frames each of the GS field, the GS title and
  SoulSilver, 100 % of dots equal.
- **The sweep.** `node tools/gpu3d/sweep.mjs OUT ROM...` boots each ROM
  in the web core with the software HD and the GPU path both on from
  power-on. Display capture's history is then the same for both. Every
  frame goes through the GPU, and every 4th frame's screens are compared
  with the core's. At k = 1 they are compared with the native screens,
  so this also checks that the GPU draws the native picture exactly.
  - What ran: 263 ROMs at 1x, 2x and 4x (`roms/3d`, polyrastertest,
    homebrew, the libnds examples, the BlocksDS 3D, capture and gl2d
    examples), 360 frames each with A/START/touch presses.
  - Results:
    - 789 of 789 runs identical over 38,181 compared frames.
    - polyrastertest driven through all 77 scenes in manual mode
      (`--hold 2@1-20 --repeat 0@40/14`): 599 frames a scale,
      identical.
  - What the sweep found and what was fixed:
    - Render-register writes mid-frame (`gpu_late`).
    - Frame reuse after such a split (`gpu_last`).
    - A switched-off DS showing the GPU's last picture.
    - A crash on a full Vertex RAM of strips, which lists more than
      6144 vertices.

    None was an edge or a dot rule: each showed whole frames from the
    wrong render.
- **The skip.** `sweep.mjs --skip` runs a second core with the skip
  (no HD, the GPU drawing every scale) in step with a reference core
  (software HD, or native at k = 1) and compares the GPU's screens with
  the reference's. 787 of 789 runs identical at 1x, 2x and 4x. The
  other two (`dsma_stress_test` 2x, `scene_ups` 4x) differ in one frame
  each and are identical on two re-runs. The web core's RTC reads the
  host clock, so two cores can run apart: the stress test's differing
  dots are its own timing printout. With a fixed clock (`ndsrun`) both
  ROMs' states match the skip off. Also: the dump harness on skip-mode
  planes (32 frames of the GS field, title and SoulSilver at 2x and 4x,
  all identical); `live.mjs`'s 1x check (60 frames each, the GPU's
  screens equal to the native ones, the pictures taken from them too);
  `rust/crates/dingbat-tests/src/bin/nds_3d_test.rs` (line costs); state field diffs (above).
- **Step 3.** The sweep with `--skip`, drawing as the app does (the
  scene only when its gen is new, only the plane rows written since
  the last upload): 789 of 789 runs identical. `live.mjs` in all three
  scenes: 100 %. `-d:nds_cost_check` agreed in every frame of the
  three scenes; their state hashes match the skip before step 3.
  `rust/crates/dingbat-tests/src/bin/nds_3d_test.rs` also checks the bound against every scene's
  line costs, and that turning the export on again over a still scene
  draws the planes afresh: before, a line whose planes were kept went
  on being taken as kept in the new, zeroed planes (`set_gp_on`), so
  every painted line came out blank until it changed. The page turns
  the export on again whenever it applies the display settings.
- **Step 4.** The sweep with `--skip`, the handback on at 1x (shown
  from the core's screens where the CPU drew the frame, as in the app):
  788 of 789; the other (`scene_lack_of_disco` 2x, where the handback is
  off, 36 dots in frame 8) was exact on two re-runs, the two cores'
  clocks again. `live.mjs`: 100 % in the three scenes, the GS title's
  1x check now through the handback. State hashes match without it.
- **The machine.** With the export on, the whole-state and screen
  hashes every 50 frames are identical to the export off (SoulSilver
  800 frames, GS field and title 600 each). All 16 DS suites
  (`tests/nds_*_test.nim`, `desktop_nds_test`) pass.

## Cost

**CPU: the export.** Host instructions over the same frames, `ndsrun
--perf-from`, macOS retired instructions:

| | HD off | export (`--gpu`) | software 2x | software 4x |
|---|---|---|---|---|
| SoulSilver walk, 800 frames | 38.5 G | 39.9 G (+3.7 %) | 66.7 G | 123.4 G |
| GS field, 600 frames | 73.1 G | 75.8 G (+3.7 %) | 103.9 G | 169.4 G |
| GS title, 600 frames | 88.9 G | 94.0 G (+5.7 %) | 171.1 G | 377.1 G |

The title's extra is its capture lines. Capture always redraws a line,
so its planes are made every frame.

**Browser, M2, Chromium**, `live.mjs`, 4x, unpaced ms a frame. The
"picture" is the scene upload plus the GPU passes, waited for each
frame:

| | native | software 4x | GPU 4x core | GPU 4x picture |
|---|---|---|---|---|
| GS field | 11.2 | 26.3 | 12.2 | 11.3 |
| GS title | 11.7 | 48.5 | 12.5 | 9.0 |
| SoulSilver | 3.4 | 5.7 | 3.4 | 3.1 |

The GPU's own time depends on its clock. The GS field's 3D pass is
5.4 ms with the GPU busy back to back, but 10.3 ms when the GPU idles
through each emulated frame and is only asked for one picture at a time.
In play the GPU's work overlaps the next frame's emulation. Paced (the
app's own loop, emulated frames a second, 60 = full speed):

| | native | software 4x | GPU 4x |
|---|---|---|---|
| GS field | 59.8 | 36.8 | 59.9 |
| GS title | 59.8 | 20.2 | 59.8 |
| SoulSilver | 59.8 | 60.0 | 59.8 |

The 3D pass alone by scale, from the dump harness on an M2 (Chromium,
GPU busy):

| | 2x | 3x | 4x |
|---|---|---|---|
| SoulSilver | 2.4 ms | 2.3 ms | 2.7 ms |
| GS field (~1600 polygons) | 3.9 ms | 3.9 ms | 5.8 ms |
| GS title | 3.4 ms | 4.5 ms | 5.9 ms (8.1 max) |

The composite and capture together take about 1 ms. The JS side
(vertex placement, bins, record table, uploads) takes 0.3-0.8 ms a frame.

**Uncapped** (`live.mjs`): frames back to back, each drawn to the canvas,
only the last waited for, so the GPU overlaps the next frame as in
fast-forward. Frames a second, measured at load about 8 (other jobs on
the Mac): compare within a row.

| | native | GPU 1x* | software 2x | GPU 2x | software 4x | GPU 4x |
|---|---|---|---|---|---|---|
| GS field | 64.5 | 59.5 | 46.9 | 60.2 | 29.2 | 61.5 |
| GS title | 60.6 | 54.9 | 31.9 | 56.0 | 15.6 | 54.6 |
| SoulSilver | 219.1 | 202.3 | 141.8 | 204.9 | 99.0 | 202.5 |

\*The GPU drawing the same 1x scene beside the core's own picture. This
is the GPU path's fixed cost, about 8 %, and the reason it stays off
at 1x.

**The 1x rasteriser** (`-d:nds_noraster`, a measurement build that
leaves the 1x frame undrawn; same frames, same run) takes 17 % of
SoulSilver's host instructions, 12 % of the GS field's and 24 % of the
GS title's.

Where the export's own cost goes (measurement builds that each leave
one part out): the composite planes are about 88 % of it (3.4-5.3 % of
the frame), the scene 0.3-0.6 %, the slot images about nothing.

**With the skip** (host instructions against the GPU off, same frames;
"skip" includes step 2):

| | export | skip, step 1 only | skip | skip + step 3 | no 1x rasteriser |
|---|---|---|---|---|---|
| SoulSilver walk | +3.9 % | -12.5 % | -12.6 % | **-16.0 %** | -16.8 % |
| GS field | +3.9 % | -7.2 % | -8.9 % | **-10.1 %** | -11.6 % |
| GS title (captures every frame) | +5.9 % | +5.8 % | +5.5 % | +5.5 % | |

"No 1x rasteriser" (`-d:nds_noraster`, GPU off) is the floor: the CPU
doing nothing for the 3D. Step 3 leaves 0.8-1.5 points above it.
Parts of step 3, same frames:

- The cost bound: 0.5 points in each. (The cost pass itself was 0.5 %
  of SoulSilver, not the 2.6 % first noted, a run that left out the
  state hashing of the others; the bound leaves 0.03 % of it.)
- `gpu_valid` and `hd_pre` on capture and VRAM-display lines only: 3
  points in SoulSilver, 1 in the GS field.
- `hd_prepare` (the planes' second compositing) now costs 0.1-0.2 %
  (a measurement build without it), as the plane cache keeps most
  lines: merging it into the line's own compositing is not worth it.

(Host instruction counts move by up to 0.7 % between runs of the same
binary on a busy Mac; each row above is from one run.)

The handback (step 4), same frames, against the GPU off:

| | skip + step 3 | + handback |
|---|---|---|
| SoulSilver walk | -15.9 % | -15.9 % |
| GS field | -10.0 % | -9.9 % |
| GS title, 600 frames (captures every frame) | +5.8 % | **+0.2 %** |
| GS from the title state, 1600 frames, no presses (not all capture) | +2.5 % | **-0.3 %** |

In the app (`live.mjs --uncapped`, two alternated runs, load 14, so
only large differences count), frames a second:

| | native | GPU 1x, no handback | GPU 1x |
|---|---|---|---|
| GS title | 79.3 / 81.2 | 72.0 / 76.0 | **79.5 / 81.6** |

The page's work per frame in the title fell from 0.25-0.29 ms to
0.04-0.05 ms.

In the app (`live.mjs`, uncapped frames a second, load 16-33; the
states stand still, so many frames reuse the last render and leave
less to skip than the walks above):

| | native | GPU 1x, no skip | GPU 1x | GPU 4x, no skip | GPU 4x |
|---|---|---|---|---|---|
| GS field | 61.0 | 58.8 | **64.7** | 57.3 | 59.5 |
| GS title | 67.3 | 62.8 | 62.0 | 50.4 | 46.2 |
| SoulSilver | 198.7 | 190.7 | 195.1 | 187.7 | 184.9 |

The GS title captures every frame: the skip does nothing there, and its
two columns differ by noise.

With step 3, on a quiet Mac (load 4-7), each mode run twice in
alternation (`live.mjs --uncapped`), frames a second:

| | native | GPU 1x, no skip | GPU 1x | GPU 4x |
|---|---|---|---|---|
| GS field | 87.3 / 85.9 | 81.5 / 80.6 | **94.5 / 95.0** | **94.5 / 94.5** |
| SoulSilver, standing | 293.1 / 293.4 | 291.1 / 291.1 | **302.9 / 299.9** | 299.0 / 297.6 |

The GS field at 4x on the GPU now runs faster than at 1x without it.
The page's own work per frame (`drawGame` with the GPU branch: the
scene's JS, the uploads, the GL calls; the GPU's time overlaps), with
step 3's uploads and scene check against the planes uploaded whole
and the scene drawn every frame (`GPU ... full`):

| | GPU 1x full | GPU 1x | GPU 4x full | GPU 4x |
|---|---|---|---|---|
| GS field | 0.31 ms | 0.15 ms | 0.43 ms | 0.21 ms |
| GS title | 0.22 ms | 0.22 ms | 0.35 ms | 0.34 ms |
| SoulSilver | 0.18 ms | 0.04 ms | 0.19 ms | 0.03 ms |

## Trying it

```
tools/serve_nds_dev.sh                      # builds both cores, serves the app
# Settings > Nintendo DS > 3D drawn by: Automatic or Graphics card, or
# ?gpu3d=1 / ndsGpu3d(true) in the console to force it
```

Settings > Nintendo DS > 3D resolution picks k as before.

- `ndsGpuBench(120)` gives the core's and the picture's ms a frame.
- `ndsGpu3d(false)` goes back to the software HD.
- The GPU path now draws at 1x too, with the skip.
  `ndsGpuSkip(false)` (or `?gpu3d-skip=0`) keeps the CPU's 3D, as
  before.
- With run-ahead on, the software HD is used.

## Tradeoffs and what is left

- **Frames that capture** still draw their 3D on the CPU: the bank's
  bytes are machine state. *Lazy capture* would let the GPU capture
  too and owe the bytes to the machine, read back from the GPU only
  when something besides the display reads the bank (the CPUs, DMA, a
  state). A survey build (a measurement probe, not kept in the tree)
  recorded, per capture into a bank A-D, what read the bank before the
  next capture into it: the CPUs and DMA through the bus; the display
  (VRAM display mode) and capture source B per line; and, per frame,
  the bank mapped where a 2D engine or the 3D renderer may read it
  (coarse: mapped, not known to be read). It says where that would pay:
  - **GS** captures 2D+3D every frame on its title and intro (600 of
    600 frames from the title state, 1276 of the first 3000 from
    power-on), and each capture is copied to main RAM (DMA or a BIOS
    copy, a whole screen a frame) besides being shown. Lazy capture
    would read back every frame: a stall each frame in WebGL2, for the
    ~2.8 ms the CPU's rasteriser takes there. Not worth it on the web.
    SoulSilver and PMD (first 3000 frames, and SoulSilver's walk)
    never capture.
  - **The 263 sweep ROMs**: 18 capture. 12 read the bank only through
    the display, capture source B, the 2D engines or 3D textures
    (dual-screen 3D, motion blur, render to texture, volumetric
    shadows); 6 read it with the CPU or DMA (bloom, two-pass 3D, two
    test ROMs, a demo).
  - The display-only cases need more than the capture on the GPU:
    engine B's BG/OBJ and the 3D's textures read the bank too, so the
    GPU would draw those from its copy as well.
  - Native builds with unified memory (iOS Metal, Apple silicon) could
    read back without the copy's cost, waiting on a fence only when the
    machine first reads the bank: the later GS's copy comes after its
    capture, the more of the GPU's work it overlaps (not measured).

- **Run-ahead.** Its look-ahead frames run the core, and their captures
  would advance `cap_1x` without the GPU seeing them. The GPU path stands
  down while run-ahead is on (`ndsGpuActive`). Fix: export the look-ahead
  frames to the GPU too, or keep `cap_1x` per timeline.
- **A lost WebGL context** builds a new renderer. The banks' HD copies
  are lost with it: captured screens show 1x until the game captures
  again.
- **Phones.** The web's GPU path is not measured on a device. The iOS
  app's Metal port is, on an iPhone 13 mini ([Metal](#metal-the-ios-app)):
  4x runs at full speed in the GS field and title where the core's HD
  runs at three quarters and a third. Thermal limits and older GPUs (the
  app targets A11 and up) are untested.
- **Desktop.** The desktop app draws with SDL 3. SDL_GPU or OpenGL 3.3
  would take the GLSL nearly as is; on a Mac, the Metal port as is.
- **Faster still.** The dot pass is about 70 % of the GPU time.
  - The per-dot divisions (`lin` on equal-w spans, `pfac` on the others)
    could take a float estimate plus one integer correction, as `pfac`
    already does for its 64-bit case. The Metal port does this for `lin`
    (`lin_r`, with 64-bit integers; exact against `lin` over millions of
    random inputs): on frames drawing a scene it moved the GS field at 4x
    from ~11.2 to ~10.2 ms and the title not at all (7.7 / 7.8 ms), so
    the divisions are not where the time goes. (A first measurement said
    -29 % on the title: a loaded Mac, and medians over frames that only
    composite.)
  - The rows pass could also skip rows the bins never reach.
- **Beyond the DS's look.** Once the GPU draws HD, things the software
  path could not afford come almost free:
  - edge marking and AA at N dots wide;
  - bilinear textures with colour-0 holes kept;
  - higher scales (6x, 8x: `HD_SUB` is exact at both).

  Each would leave dot-for-dot agreement with the software HD.

The **"just upscale" variant** is in gpu3d.js as `upscale(frame3d,
smooth)`. It scales the 1x 3D layer (nearest, or smoothed between the
dots showing 3D) and composites it at HD. It costs nothing on the CPU
and about 0.5 ms on the GPU. Against the real HD screens it matches 71 %
of the GS field's dots and 90 % of SoulSilver's. It keeps 2D crisp and
re-blends 3D over 2D at HD, but it adds no detail: no sub-dot edges, no
texel detail, outlines still 4 dots thick at 4x. A classic triangle
rasteriser (what most emulators do) was not built. It would be faster on
the GPU, but it loses the DS's edge rules, n-gon interpolation, the
translucent-ID rule and exact blending over a transparent clear (WebGL2
has no framebuffer fetch).

## Metal (the iOS app)

Settings > Nintendo DS > "3D drawn by" in the iOS app, as on the web
(`NdsState.gpu`: Automatic, the default, Graphics card, Processor;
`nds-display`'s `gpu`): the DS's 3D drawn by Metal,
`ios/Dingbat/Sources/NdsGpu3d.swift` and `NdsGpu3dShader.swift`, a port
of `web/nds/gpu3d.js`, fed by the same export through the C API
(`dingbat_nds_set_gpu` / `_skip` / `_handback`, `dingbat_nds_gpu_*`,
`dingbat_nds_gpu_current`, `dingbat_nds_put_screens`, in
`rust/crates/dingbat-ios/src/api.rs` and `ios/include/dingbat.h`). Automatic and
Graphics card are the same on iOS (every device's GPU is a hardware one):
Metal wherever the renderer builds. A line under the choice says what
draws the 3D and why (`NdsState.gpuStatus`); a failure while drawing hands
the 3D to the core for the run without changing the choice
(`GameRenderer.ndsGpuFailure`). DEBUG `-nds-gpu 1|0|auto` sets it.

- **The port.** The per-dot logic is the WebGL shaders' line for line
  (MSL is C++, so left shifts of negative values go through `uint`).
  The plumbing differs:
  - compute kernels over buffers (rows, raster, post, composite,
    capture) in place of fragment passes over 1024-wide data textures;
  - one serial compute encoder a frame, in the presenter's command
    buffer, before the screens are drawn from its texture (R16Uint,
    256k x 384k; `GameRenderer.encodeNds`);
  - three frames of shared input buffers (the scene, the texture and
    palette images, engine A's planes by changed rows, the lines);
    records, raster target, 3D frame and the banks' HD copies on the GPU;
  - a frame is the export's epoch, and the texture images' version is
    process-wide (`gpu3d.rs tex_serial`), so a renderer kept across
    games draws the new one's (a per-core count would restart);
  - shaders compiled at run time, as `PresentShader.swift` is (no
    offline Metal toolchain), with fast math off; built only for a DS
    game or the DS settings (`NdsState.coreHd`), not at launch.
- **In the app**, as on the web: the export at every scale, the skip on
  (DEBUG `-nds-gpu-noskip` turns it off) and the handback at 1x
  (`NdsState.applyCore`). The app's pictures come from the core's 1x
  screens, so before one is taken (`GameSession.currentImage`: library,
  slot and session pictures, the hero, Report a Bug; `captureState`: a
  state's screens and thumbnail; the screenshot)
  `GameRenderer.syncNdsScreens` reads the GPU's screens back (every k-th
  dot) into the core's (`dingbat_nds_put_screens`), once a frame, only if
  the readback completed. Switching to Processor does the same first.
  Rewind snapshots are drawn whole by the core (the skip section). The
  glow, clips and Record are off for DS games anyway.
- **The harness**, `tools/gpu3d/metal`: the app's core library built
  for macOS (its audio ring fills and nothing drains it, so silent) and
  the app's renderer, without the app.
  ```
  tools/gpu3d/metal/build.sh                       # -> /tmp/ndsmetal/ndsmetal
  ndsmetal ROM STATE [--frames N] [--warm N] [--k K] [--mode cpu|hd|gpu|skip]
           [--check [--then ROM2,STATE2]] [--press FILE] [--png FILE]
           [--rewind] [--sync] [--ablate N]
  ```
  `--check` has the core draw its software HD too and compares every
  frame dot for dot (warm-up included); `--then` loads a second game into
  the same renderer and checks it too. The timings: the process's
  instructions a frame (`proc_pid_rusage`, Metal's driver threads
  included), the thread's CPU time for the core and the encode, and each
  command buffer's GPU span, split into frames drawing a scene and frames
  reusing it (GS draws a scene every other frame; the reuse ones only
  composite). `--press` takes a file holding an ndsrun `--press` spec (no
  LID). Rewind is off unless `--rewind` (the app has it on).
- **Checked** (M2): GS field (from frame 28000, walking), GS title
  (display capture every frame) and SoulSilver walking (from 9600), at
  1x, 2x, 3x and 4x: every frame exact (600-800 each). The skip's
  pictures (and the handback's at 1x) equal the exact runs' at three
  points in each, at 1x and 4x. A game switch (GS, then SoulSilver, in
  one renderer) exact at 1x, 2x and 4x (before the process-wide texture
  version, every SoulSilver frame was wrong). A review's probes: 2 frames
  in flight at 4x exact on all three; `lin_r` and the 64-bit depth equal
  to the two-word versions over millions of random inputs.
  `rust/crates/dingbat-tests/src/bin/ios_api_test.rs` covers the C API: the export on, off and set
  again, current around a load and a rewind, `put_screens`, a rewind
  under the skip showing the same picture as without it.
- **Cost**, millions of instructions a frame on the Mac (the iOS
  library's `-d:release`, built for macOS; rewind off unless said):

  | | CPU 1x | software 2x | software 4x | Metal 4x, no skip | Metal 1x skip | Metal 4x skip |
  |---|---|---|---|---|---|---|
  | GS field | 147.9 | 208.6 | 332.2 | 151.9 | 135.4 | 135.8 |
  | GS title | 192.3 | 370.5 | 793.7 | 207.0 | 192.2 (handback) | 206.9 |
  | SoulSilver walk | 59.9 | 103.0 | 189.0 | 60.6 | 51.4 | 51.5 |

  - HD at any scale costs the CPU what 1x does: 4x is 54-74 % fewer
    instructions than the software 4x. The export without the skip
    adds 1-8 % to the CPU's 1x (the planes, and the title's captures).
  - The skip at 1x: -8.5 % (GS field), -14 % (SoulSilver), -0.1 % (GS
    title, the handback).
  - With rewind on (a later build, the same Mac; CPU 1x vs Metal 1x skip):
    GS field 152.7 vs 144.2 (-5.5 %), SoulSilver 57.7 vs 53.7 (-7 %), GS
    title 195.9 vs 196.5 (+0.3 %). The ring costs 3-6 % on its own; its
    snapshot frames drawn whole add 2-4 % under the skip.
  - The renderer's own CPU work (binning, copies, encoding) is
    0.07-0.32 ms a frame.
- **GPU time** a frame that draws a scene (M2, quiet Mac, the command
  buffer's span, mean; frames reusing the scene take 0.1-0.5 ms):

  | | 2x | 4x |
  |---|---|---|
  | GS field | 4.3 | 10.4 |
  | GS title | 3.7 | 7.9 |
  | SoulSilver walk | 2.5 | 3.9 |

  - The title at 4x: raster is ~85 % of it (passes left out with
    `--ablate`).
- **On a phone** (iPhone 13 mini, A15 with a 4-core GPU; 2026-11-06): a
  Debug build with Swift optimised, `-gpu-stats` (`GameRenderer.swift
  PerfStats`: a line a second into tmp/gpustats.txt), the GS states in
  the app's Documents, muted, rewind on. At normal speed, the Metal
  columns without the skip (measured before it was on in the app):

  | | CPU HD 2x | Metal 2x | CPU HD 4x | Metal 4x |
  |---|---|---|---|---|
  | GS field, fps (lowest second) | 59 (51) | 60 (60) | 44 (41) | 61 (59) |
  | GS title, fps | | | 21 (19) | 60 (60) |
  | the core's ms a frame (field) | 17.0 | 11.3 | 22.7 | 10.4 |
  | GPU span a command buffer (field, mean; max) | 0.9 | 6.0; 15 | 1.0 | 21; 36 |

  - The GPU spans are upper bounds, not busy time: command buffers
    queue (up to three), so their spans overlap (21 ms a buffer at 60 a
    second is more than a second a second). What the table shows for
    sure is the frame rate: 4x at full speed in both scenes.
  - Fast-forward is the wrong measure there: it counts the core's frames
    per refresh, and a GPU-bound present holds them back (field 4x:
    43 fps Metal, 37 CPU).
  - With the skip, as the app now runs (main 0ed14c6a, rewind on,
    normal speed, two alternated pairs): the core's frame 9.9 / 11.2 ms
    on the CPU at 1x against 9.75 / 10.5 ms on Metal at 1x (the Mac's
    instructions say -5.5 %; wall time on the phone is noisy), 60 fps in
    all; Metal 4x 60 fps (lowest 59). The library and session pictures
    taken with the skip on show the 3D (SoulSilver's house), framed as
    the CPU's.
  - So on this phone Metal makes 4x playable where the CPU's HD runs at
    a third (title) to three quarters (field) of full speed, and 2x
    steady where the CPU's dips to 51. Older phones (A11-A14) are
    untested; at 4x a frame can also reach the screen up to two
    refreshes later than at 1x (queued command buffers).
- **Against the web renderer** on the same Mac (Chromium, WebGL2 over
  ANGLE's Metal backend), each frame's picture waited for
  (`ndsGpuBench`'s "picture"; `--sync` here), on a loaded machine:
  title 4x 6.9 ms web vs 6.1 Metal, field 4x 4.4 vs 4.3. Mostly the
  round trip; headless Chromium returned no timer-query results, so the
  GPU-only times were not compared. The structural differences: no JS,
  no ANGLE translation or validation, 64-bit integers, buffers in place
  of data textures, and unified memory with shared buffers.
- **What is left**: Metal on older phones; frames run several at a time
  (fast-forward, catch-up) encode only the last one, so display
  captures in the frames between are missed at 2x-4x (the web's design
  too; the handback covers 1x).

## Files

- `rust/crates/dingbat-core/src/nds/gpu3d/gpuexport.rs`: the scene's words and the slot
  images.
- `gpu3d.rs` (`set_gpu`, `export_gpu`), `gpu.rs` (`set_gpu`,
  `gpu_valid`, `gpu_line`, `gpu_frames`), `engine2d.rs`
  (`gpu_paint_line`, `gp_*`), `nds.rs set_gpu_export`, and savestate
  skip lists for all of them.
- `rust/crates/dingbat-em-nds/src/dingbat_nds_wasm.rs`:
  - `nds_set_gpu`, `nds_gpu_frames`;
  - `nds_gpu_scene` / `_len`;
  - `nds_gpu_tex` / `pal` / `plane` / `plane2` / `lines`.
- `web/nds/gpu3d.js`: the renderer.
- `web/glpresent.js`: `frame.glTexture`.
- `web/index.js`: `ndsGpu3d`, `ndsGpuTexture`, `ndsGpuBench`.
- The skip: `render.rs render_costs` (`draw_polygon[S, P]`),
  `gpu3d.rs` (`gpu_skip`, `px_need`, `px_ok`, `touch_line`,
  `settle_dots`), `gpu.rs` (`none3d`, `gpu_skipping`, `want_dots`),
  `engine2d.rs` (`gpu_paint_line`'s `clear3d`, `gp_on`),
  `rewinding.rs nds_rewind_frame`, `rewind.rs push_next`,
  `nds_set_gpu_skip`, `index.js ndsGpuSkip` / `ndsGpuRgba`.
- `rust/crates/dingbat-tools/src/bin/ndsrun.rs`: `--gpu`, `--gpu-skip`, `--gpu-dump`.
- `tools/gpu3d/run.mjs`: the dump harness.
- `tools/gpu3d/live.mjs`: the live check and timings (`--uncapped`
  picks and orders the uncapped modes; `GPU ... full` uploads the
  planes whole and draws every scene).
- Step 3: `render.rs cost_bound` / `costs_fit`, `gpu3d.rs`
  (`cost_fits`, `scene_serial`), `gpu.rs`
  (`gpu_epoch`, `gpu_row_at` / `gpu_row2_at`, `gpu_valid` on capture
  and VRAM-display lines only), `nds_gpu_epoch` / `nds_gpu_rows`,
  `gpu3d.js planeRows`, `index.js ndsGpuTexture`.
- Step 4, the handback: `gpu.rs` (`gpu_handback`, `gpu_cpu`,
  `gpu_frame_cpu`; `gpu_line`'s CPU frames), `gpu3d.rs` (`gpu_idle`,
  `gpu_owed`), `nds.set_gpu_handback`, `nds_set_gpu_handback` /
  `nds_gpu_frame_cpu`, `index.js ndsApplyHd` / `ndsGpuTexture`,
  `ndsrun --gpu-handback`.
- The setting: `index.js` (`ndsGpuProbeRun`, `ndsGpuChoice`,
  `ndsGpuStatus`, `ndsGpuTexture`'s failure hand-back; `ndsGpu555`,
  `ndsGpuPutScreens` before a state; `ndsGpuShowing` on
  `_nds_gpu_current`), `rust/crates/dingbat-em-nds/src/dingbat_nds_wasm.rs` (`nds_gpu_current`,
  `nds_put_screens`, `screensReplacedAt`), `index.html`
  (`data-nds-chips="gpu"`, `#nds-gpu-status`), `sw.js` (cached on first
  fetch), `tests/nds.test.mjs`.
- Metal: `ios/Dingbat/Sources/NdsGpu3d.swift`, `NdsGpu3dShader.swift`;
  `GameRenderer.swift` (`ndsGpu`, `ndsGpuFailure`, `encodeNds`,
  `canEncode`, `syncNdsScreens`, DEBUG `PerfStats` / `-gpu-stats`);
  `NdsState.swift` (`GpuChoice`, `gpu`, `coreHd`, `applyCore`,
  `gpuStatus`, `gpuSkip` / `-nds-gpu-noskip`); `NdsViews.swift`
  (`NdsSettingsPane`'s row); `GameSession.captureState` /
  `currentImage`, `PlayView` `Share.screenshot`; `rust/crates/dingbat-ios/src/api.rs`
  (`dingbat_nds_set_gpu*`, `dingbat_nds_gpu_*`, `_gpu_current`,
  `_put_screens`, `ndsScreensReplacedAt`, `present_live` /
  `present_frame`); `rust/crates/dingbat-tests/src/bin/ios_api_test.rs`; `tools/gpu3d/metal/`.
