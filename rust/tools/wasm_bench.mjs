// Headless web-core harness: loads one emscripten build of the web cores
// (Nim's web/em.js + web/nds/nds.js, or Rust's rust/web-em/ ones) in Node,
// boots a ROM through the exports web/ calls, and prints
//   - a digest of every frame's pixels and of every frame's audio, the final
//     frame's hash, the audio sample count and the plain state's hash: equal
//     lines from two builds mean frame-identical output;
//   - with --state, a save-state round trip (state out, K frames, state in,
//     the same K frames again: both runs' hashes must match);
//   - wall time per frame after a warm-up, best of --reps fresh boots.
//
//   node rust/tools/wasm_bench.mjs <module dir> <rom> [options]
//
// <module dir> holds em.js/em.wasm and nds/nds.js/nds.wasm linked for Node
// (`-s ENVIRONMENT=web,node`; the .wasm is byte-identical to the web one).
// rust/tools/wasm_bench.sh builds both languages' copies and runs this.
//
// Options:
//   --frames N        frames per run (default 1200; DS 600)
//   --warm W          untimed frames before the clock starts (default 300; DS 150)
//   --reps R          timed runs, each from a fresh boot; best is reported (3)
//   --tick loop|bench GB/GBA per-frame call: loop_tick (the page's frame:
//                     rewind ring, LCD response) or benchFrames(1) (the core
//                     alone). Default loop. DS always nds_run_frame.
//   --no-sav          ignore <rom stem>.sav beside the ROM
//   --state           also check the save-state round trip
//   --hashes FILE     write one line per frame: frame, pixel hash, audio hash
//   --save-state FILE write the packed state after the hash run
//   --load-state FILE load this packed state right after boot (cross-build)
//   --no-time         hash run only
//   --hd K            DS: the core draws the 3D at K x (2-4), as Settings >
//                     3D resolution with "3D drawn by: Processor"; the HD
//                     screens join the pixel hash
//   --gpu             DS: the core as the page runs it with the host GPU
//                     drawing the 3D (scene exported, the core's own 3D
//                     skipped where nothing reads it); with --hd K the page's
//                     settings at K x. The exported scene joins the pixel hash.
//                     The GPU's own work is the page's, the same for any core.
//   --real-clock      let the RTCs read the real time (frozen by default)
//
// Input: a fixed script (Start at frame 0 mod 120, A at 60 mod 120, each
// held 6 frames) so games get past their title screens the same way on
// every build. The last line is `RESULT {json}` for scripts.
import { readFileSync, writeFileSync, existsSync } from "node:fs";
import { createRequire } from "node:module";
import { createHash } from "node:crypto";
import { performance } from "node:perf_hooks";
import path from "node:path";
import vm from "node:vm";

const argv = process.argv.slice(2);
const positional = [];
const opt = {};
for (let i = 0; i < argv.length; i++) {
  const a = argv[i];
  if (!a.startsWith("--")) { positional.push(a); continue; }
  const k = a.slice(2);
  if (["no-sav", "state", "no-time", "real-clock", "gpu"].includes(k)) opt[k] = true;
  else opt[k] = argv[++i];
}
if (positional.length !== 2) {
  console.error("usage: node wasm_bench.mjs <module dir> <rom> [--frames N] [--warm W] [--reps R] " +
    "[--tick loop|bench] [--no-sav] [--state] [--hashes FILE] [--save-state FILE] " +
    "[--load-state FILE] [--no-time] [--hd K] [--gpu]");
  process.exit(2);
}
const modDir = path.resolve(positional[0]);
const romPath = path.resolve(positional[1]);
const ext = path.extname(romPath).toLowerCase();
const isDs = ext === ".nds";
const frames = +(opt.frames ?? (isDs ? 600 : 1200));
const warm = +(opt.warm ?? (isDs ? 150 : 300));
const reps = +(opt.reps ?? 3);
const tick = opt.tick ?? "loop";
const stateK = 120;

// The cartridge and DS clocks read the host's time of day (Date.now, through
// emscripten's clock_gettime): frozen, so runs, builds and a state's replay
// see the same date. performance.now, which times the runs, is left alone.
if (!opt["real-clock"]) {
  const fixed = Date.UTC(2026, 0, 1, 12, 0, 0);
  Date.now = () => fixed;
}

const romBytes = readFileSync(romPath);
const savPath = romPath.slice(0, -ext.length) + ".sav";
const savBytes = !opt["no-sav"] && existsSync(savPath) ? readFileSync(savPath) : null;

const sha = (...bufs) => {
  const h = createHash("sha256");
  for (const b of bufs) h.update(b);
  return h.digest("hex");
};

// One button script for both machines: [press frame mod 120, id key].
const SCRIPT = [[0, "start"], [60, "a"]];
const HOLD = 6;
const inputsAt = (f) => {
  const out = [];
  const m = f % 120;
  for (const [at, key] of SCRIPT) {
    if (m === at) out.push([key, 1]);
    if (m === at + HOLD) out.push([key, 0]);
  }
  return out;
};

// --- The two machines behind one interface ----------------------------------

async function loadEm() {
  // em.js is a classic script that sets the page's global Module (and FS);
  // run it at global scope as a <script> tag would.
  const file = path.join(modDir, "em.js");
  const ready = new Promise((resolve) => {
    globalThis.Module = {
      print: (s) => console.log("[em] " + s),
      printErr: (s) => console.error("[em] " + s),
      onRuntimeInitialized: resolve,
    };
  });
  globalThis.require = createRequire(file);
  globalThis.__dirname = modDir;
  globalThis.__filename = file;
  vm.runInThisContext(readFileSync(file, "utf8"), { filename: file });
  await ready;
  const M = globalThis.Module;
  const ids = { a: 4, start: 7 };
  const gba = ext === ".gba";
  const [w, h] = gba ? [240, 160] : [160, 144];
  const romName = "rom" + ext;
  // As the page reads it (EXPORT_ALL puts the memory on Module); a fresh
  // view each time, since the buffer is replaced when memory grows.
  const heap = () => new Uint8Array(M.memory.buffer);
  const copyIn = (bytes) => {
    const p = M._malloc(bytes.length);
    heap().set(bytes, p);
    return p;
  };
  return {
    boot() {
      M.FS.writeFile(romName, romBytes);
      try { M.FS.unlink("rom.sav"); } catch {}
      if (savBytes) M.FS.writeFile("rom.sav", savBytes);
      M.ccall("initFromEmscripten", null, ["string"], [romName]);
    },
    frame: tick === "bench" ? () => M._benchFrames(1) : () => M._loop_tick(),
    input(key, down) { M._setInput(ids[key], down); },
    pixels() {
      const p = M._wasm_native_fb_ptr();
      return heap().subarray(p, p + w * h * 2);
    },
    audio() {
      const n = M._getAudioBufferLen();
      const p = M._getAudioBufferPtr();
      return { n, bytes: n ? heap().subarray(p, p + n * 4) : new Uint8Array(0) };
    },
    clearAudio() { M._clearAudioBuffer(); },
    statePacked() {
      const n = M._wasm_state_size();
      const p = M._wasm_state_data();
      return heap().slice(p, p + n);
    },
    statePlain() {
      const n = M._wasm_state_plain_size();
      const p = M._wasm_state_data();
      return heap().slice(p, p + n);
    },
    loadState(bytes) {
      const p = copyIn(bytes);
      const ok = M._wasm_load_state(p, bytes.length, 0);
      M._free(p);
      if (!ok) throw new Error("wasm_load_state refused: " + M.UTF8ToString(M._wasm_state_error()));
    },
  };
}

async function loadNds() {
  const file = path.join(modDir, "nds", "nds.js");
  const createNdsCore = createRequire(file)(file);
  const M = await createNdsCore({
    print: (s) => console.log("[nds] " + s),
    printErr: (s) => console.error("[nds] " + s),
  });
  const ids = { a: 0, start: 3 };
  const W = 256 * 192 * 2;
  const top = new Uint8Array(W), bottom = new Uint8Array(W);
  const hd = +(opt.hd ?? 1), gpu = !!opt.gpu;
  return {
    boot() {
      // display settings, kept across boots; with the GPU drawing, the core's
      // own HD is off and a frame it must draw itself comes back only at 1x
      M._nds_set_gpu(gpu ? 1 : 0);
      M._nds_set_gpu_skip(gpu ? 1 : 0);
      M._nds_set_gpu_handback(gpu && hd <= 1 ? 1 : 0);
      M._nds_set_hd(gpu ? 1 : hd);
      const rp = M._nds_rom_alloc(romBytes.length);
      M.HEAPU8.set(romBytes, rp);
      let sp = 0;
      if (savBytes) { sp = M._malloc(savBytes.length); M.HEAPU8.set(savBytes, sp); }
      // No BIOS or firmware: the HLE BIOS and synthesized firmware, as a
      // page with none set up.
      if (!M._nds_boot(0, 0, 0, 0, 0, 0, sp, savBytes ? savBytes.length : 0)) throw new Error("nds_boot failed");
      if (sp) M._free(sp);
    },
    frame: () => M._nds_run_frame(),
    input(key, down) { M._nds_set_button(ids[key], down); },
    pixels() {
      const t = M._nds_fb555_top(), b = M._nds_fb555_bottom();
      top.set(M.HEAPU8.subarray(t, t + W));
      bottom.set(M.HEAPU8.subarray(b, b + W));
      const parts = [top, bottom];
      if (hd > 1 && !gpu) {
        const ht = M._nds_hd_fb555_top(), hb = M._nds_hd_fb555_bottom(), n = W * hd * hd;
        if (!ht || !hb) throw new Error("no HD screens");
        parts.push(M.HEAPU8.slice(ht, ht + n), M.HEAPU8.slice(hb, hb + n));
      }
      if (gpu) {
        const sp = M._nds_gpu_scene(), n = M._nds_gpu_scene_len() * 4;
        if (sp) parts.push(M.HEAPU8.slice(sp, sp + n));
      }
      return Buffer.concat(parts);
    },
    audio() {
      const n = M._nds_audio_frames();
      const p = M._nds_audio_ptr();
      return { n: n * 2, bytes: n ? M.HEAPU8.subarray(p, p + n * 8) : new Uint8Array(0) };
    },
    clearAudio() { M._nds_audio_clear(); },
    statePacked() {
      const n = M._nds_state_size(0);
      const p = M._nds_state_data();
      return M.HEAPU8.slice(p, p + n);
    },
    statePlain() {
      const n = M._nds_state_plain_size();
      const p = M._nds_state_data();
      return M.HEAPU8.slice(p, p + n);
    },
    loadState(bytes) {
      const p = M._malloc(bytes.length);
      M.HEAPU8.set(bytes, p);
      const ok = M._nds_state_load(p, bytes.length);
      M._free(p);
      if (!ok) throw new Error("nds_state_load refused: " + M.UTF8ToString(M._nds_state_error()));
    },
  };
}

// --- Runs --------------------------------------------------------------------

const core = isDs ? await loadNds() : await loadEm();

// Frames [from, to) with the input script; per-frame hashes when `hashes`.
function run(from, to, hashes) {
  let samples = 0;
  for (let f = from; f < to; f++) {
    for (const [key, down] of inputsAt(f)) core.input(key, down);
    core.frame();
    const a = core.audio();
    samples += a.n;
    if (hashes) hashes.push([f, sha(core.pixels()), sha(a.bytes)]);
    core.clearAudio();
  }
  return samples;
}

const releaseAll = () => { for (const [, key] of SCRIPT) core.input(key, 0); };

const result = { rom: path.basename(romPath), module: modDir, frames, tick: isDs ? "nds" : tick };

core.boot();
if (opt["load-state"]) core.loadState(readFileSync(opt["load-state"]));
const hashes = [];
result.samples = run(0, frames, hashes);
const all = createHash("sha256"), allAudio = createHash("sha256");
for (const [, p, a] of hashes) { all.update(p); allAudio.update(a); }
result.frameDigest = all.digest("hex");
result.audioDigest = allAudio.digest("hex");
result.finalFrame = hashes[hashes.length - 1][1];
result.statePlain = sha(core.statePlain());
if (opt.hashes) writeFileSync(opt.hashes, hashes.map((r) => r.join(" ")).join("\n") + "\n");
if (opt["save-state"]) writeFileSync(opt["save-state"], core.statePacked());
console.log(`${result.rom}: ${frames} frames  pixels ${result.frameDigest.slice(0, 16)}  ` +
  `audio ${result.audioDigest.slice(0, 16)} (${result.samples} samples)  final ${result.finalFrame.slice(0, 16)}  ` +
  `state ${result.statePlain.slice(0, 16)}`);

if (opt.state) {
  releaseAll();
  const image = core.statePacked();
  const a = [], b = [];
  run(frames, frames + stateK, a);
  releaseAll();
  core.loadState(image);
  run(frames, frames + stateK, b);
  const pixDiff = a.filter((r, i) => r[1] !== b[i][1]).length;
  const audDiff = a.filter((r, i) => r[2] !== b[i][2]).length;
  // Pixels must match. Audio may not: a state carries the machine, not the
  // host-side output filter, so the first frames after a load can differ in
  // their samples (both languages alike); the replay digest compares that
  // across builds.
  result.stateRoundTrip = pixDiff === 0 ? "ok" : "MISMATCH";
  result.stateAudioFramesDiffering = audDiff;
  result.stateBytes = image.length;
  result.stateReplayDigest = sha(...b.map((r) => r[1] + r[2]));
  console.log(`  state round trip (${image.length} bytes packed, ${stateK} frames replayed): pixels ` +
    (pixDiff === 0 ? "identical" : `MISMATCH in ${pixDiff} frames (` +
      a.filter((r, i) => r[1] !== b[i][1]).slice(0, 8).map((r) => r[0]).join(" ") + ")") +
    `, audio differs in ${audDiff} frames; replay ${result.stateReplayDigest.slice(0, 16)}`);
}

if (!opt["no-time"]) {
  const times = [], boots = [];
  for (let r = 0; r < reps; r++) {
    // A reboot into memory the first boot already grew: the ROM's copy in
    // and the machine's construction, not the heap's growth.
    const b0 = performance.now();
    core.boot();
    boots.push(performance.now() - b0);
    run(0, warm, null);
    const t0 = performance.now();
    run(warm, frames, null);
    times.push((performance.now() - t0) / (frames - warm));
  }
  result.msPerFrame = Math.min(...times);
  result.msRuns = times;
  result.bootMs = Math.min(...boots);
  console.log(`  ${result.msPerFrame.toFixed(3)} ms/frame (best of ${reps}: ` +
    times.map((t) => t.toFixed(3)).join(" ") + `; frames ${warm}..${frames}); boot ${result.bootMs.toFixed(1)} ms`);
}
console.log("RESULT " + JSON.stringify(result));
process.exit(0);
