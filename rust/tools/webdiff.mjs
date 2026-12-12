// Web export-layer differential test: loads the Nim web cores and the Rust
// ones side by side in Node and drives the same scripted export calls on
// both, comparing every observable result (pixels, audio, state bytes,
// return codes, error text, FS battery files, ...). Each scenario stops at
// its first difference and prints it.
//
//   rust/tools/webdiff.sh build          link both module sets for Node
//   rust/tools/webdiff.sh [options]      run (wraps this file)
//   node rust/tools/webdiff.mjs --nim <dir> --rust <dir> [options]
//
// <dir> holds em.js/em.wasm + nds/nds.js/nds.wasm linked with
// `-s ENVIRONMENT=web,node` (rust/tools/wasm_bench.sh build does both:
// WASM_BENCH_DIR=<dir> wasm_bench.sh build both). Each module is loaded
// in its own function scope, so any number of instances coexist.
//
// Options:
//   --roms DIR        the games (GB/GBC/GBA and the DS one; default tests/roms)
//   --test-roms DIR   GB/GBA homebrew (default tests/roms)
//   --nds-roms DIR    DS homebrew test ROMs (default: --roms)
//   --rom role=PATH   override one ROM (roles: see ROLES below; --list shows them)
//   --gba-bios PATH   also run the real-BIOS modes with this bios.bin
//   --only a,b        scenarios whose name contains any of these
//   --skip a,b        ...or does not
//   --scale X         multiply every frame count (default 1)
//   --keep-going      report every difference, not only the first per scenario
//   --list            print scenarios and ROM roles, run nothing
//
// The wall clock is pinned: Date.now is a function of the frame being run
// (2026-01-01 12:00 UTC + frame/60 s), performance.now is constant, so the
// RTCs read the same time on both cores. State images carry no build id or
// timestamp of their own. Raw pointers are never compared, only whether
// they are nil and the bytes behind them. Packed states are compared by
// meaning instead of bytes: the 32-byte header plus the inflated body, and
// the packed length the size exports return is left out,
// because the port deflates with miniz_oxide where Nim uses zippy (same
// level, other bitstream; rust/PHASE2_SPLIT.md). The scenarios marked
// KNOWN measure what that choice changes: ring and clip capacity under a
// byte cap. nds_rewind_bytes is compared only as nonzero for the same
// reason. WEBDIFF_SELFTEST=1 perturbs the Rust side's input to prove the
// comparisons bite.
import { readFileSync, existsSync } from "node:fs";
import { inflateSync } from "node:zlib";
import { createRequire } from "node:module";
import { createHash } from "node:crypto";
import path from "node:path";
import { fileURLToPath } from "node:url";

const here = path.dirname(fileURLToPath(import.meta.url));
const repo = path.resolve(here, "../..");

// --- Options -----------------------------------------------------------------

const opt = { only: [], skip: [], rom: {}, scale: 1, keepGoing: false, list: false };
{
  const a = process.argv.slice(2);
  for (let i = 0; i < a.length; i++) {
    const k = a[i];
    const v = () => a[++i];
    if (k === "--nim") opt.nim = v();
    else if (k === "--rust") opt.rust = v();
    else if (k === "--roms") opt.roms = v();
    else if (k === "--nds-roms") opt.ndsRoms = v();
    else if (k === "--test-roms") opt.testRoms = v();
    else if (k === "--rom") { const [r, p] = v().split("="); opt.rom[r] = p; }
    else if (k === "--gba-bios") opt.gbaBios = v();
    else if (k === "--only") opt.only = v().split(",");
    else if (k === "--skip") opt.skip = v().split(",");
    else if (k === "--scale") opt.scale = +v();
    else if (k === "--keep-going") opt.keepGoing = true;
    else if (k === "--list") opt.list = true;
    else { console.error("unknown option " + k); process.exit(2); }
  }
}
const romsDir = opt.roms ?? path.join(repo, "tests/roms");
const ndsDir = opt.ndsRoms ?? romsDir;
const testDir = opt.testRoms ?? path.join(repo, "tests/roms");
const N = (n) => Math.max(1, Math.round(n * opt.scale));

const ROLES = {
  gb: [romsDir, "PokemonBlue.gb"],           // DMG, SGB-enhanced, MBC3 battery
  gbc: [romsDir, "PokemonCrystal.gbc"],      // CGB, MBC3 + RTC
  gbc2: [romsDir, "PokemonSilver.gbc"],      // another GBC game (wrong-ROM states)
  gba: [romsDir, "PokemonEmerald.gba"],      // flash 128K + RTC, MP2K
  gba2: [romsDir, "PokemonFireRed.gba"],     // another GBA game
  gbagsun: [romsDir, "GoldenSun.gba"],       // Camelot "Bon" sound HLE
  gbalink: [testDir, "linktest.gba"],        // SIO multi-mode homebrew
  gblink: [testDir, "gblinktest.gb"],        // GB serial homebrew
  gbaflick: [testDir, "lcdflicker.gb"],      // LCD response
  sgb: [testDir, "sgbtest.gb"],              // SGB packets
  gbarumble: [testDir, "rumbletest.gba"],    // GBA GPIO rumble
  gbaedge: [testDir, "gbaedge.gba"],         // a GBA homebrew to patch game codes into
  oldgba: [testDir, "oldstate-0.gba"],       // with oldstate-*.state
  nds: [romsDir, "PokemonSoulSilver.nds"],
  nds3d: [ndsDir, "gx_tri.nds"],
  nds2d: [ndsDir, "2d_sprites.nds"],
  ndstext: [ndsDir, "2d_text.nds"],
  ndssave: [ndsDir, "save_write.nds"],
  ndscheat: [ndsDir, "cheat_probe.nds"],
  ndspower: [ndsDir, "fw_power.nds"],
  ndsslot2: [ndsDir, "slot2_probe.nds"],
  ndsperiph: [ndsDir, "periph_suite.nds"],
  ndssnd: [ndsDir, "snd_suite.nds"],
};
const romPath = (role) => opt.rom[role] ?? path.join(...ROLES[role]);
const romCache = new Map();
const rom = (role) => {
  if (!romCache.has(role)) {
    const p = romPath(role);
    if (!existsSync(p)) throw new Skip(`ROM ${role} missing: ${p}`);
    romCache.set(role, new Uint8Array(readFileSync(p)));
  }
  return romCache.get(role);
};
class Skip extends Error {}

// --- Pinned clock ------------------------------------------------------------

const CLOCK_BASE = Date.UTC(2026, 0, 1, 12, 0, 0);
let clockMs = CLOCK_BASE;
Date.now = () => clockMs;
performance.now = () => 1000;
const setClock = (frame) => { clockMs = CLOCK_BASE + Math.floor((frame * 1000) / 60); };

// --- Export inventory and coverage --------------------------------------------

const EM_EXPORTS = (() => {
  const t = readFileSync(path.join(repo, "web/types/em.d.ts"), "utf8");
  const body = t.slice(t.indexOf("wasm exports generated"));
  return [...body.matchAll(/^\s+_(\w+)\?\(/gm)].map((m) => m[1]);
})();
const NDS_EXPORTS = (() => {
  const t = readFileSync(path.join(repo, "src/dingbat_nds_wasm.nims"), "utf8");
  const list = t.match(/EXPORTED_FUNCTIONS=([^ ]+)/)[1].split(",").map((s) => s.slice(1));
  return list.filter((n) => !["main", "malloc", "free"].includes(n));
})();
const COV = { em: new Set(), nds: new Set() };

// --- Module loading ------------------------------------------------------------

const compiled = new Map();
const compile = async (file) => {
  if (!compiled.has(file)) compiled.set(file, await WebAssembly.compile(readFileSync(file)));
  return compiled.get(file);
};
const hookWasm = (mod) => ({
  print: () => {},
  printErr: (s) => { if (process.env.WEBDIFF_VERBOSE) console.error("  [core] " + s); },
  instantiateWasm(imports, ok) {
    WebAssembly.instantiate(mod, imports).then((inst) => ok(inst, mod));
    return {};
  },
});

async function loadEm(lang) {
  const dir = path.resolve(lang === "nim" ? opt.nim : opt.rust);
  const file = path.join(dir, "em.js");
  const M = hookWasm(await compile(path.join(dir, "em.wasm")));
  const ready = new Promise((r) => (M.onRuntimeInitialized = r));
  // em.js is a classic script that fills a global Module: run it as a
  // function body so each instance gets its own.
  new Function("Module", "require", "__dirname", "__filename", readFileSync(file, "utf8"))(
    M, createRequire(file), dir, file);
  await ready;
  return new Side(lang, "em", M);
}

async function loadNds(lang) {
  const dir = path.resolve(lang === "nim" ? opt.nim : opt.rust);
  const file = path.join(dir, "nds", "nds.js");
  const M = await createRequire(file)(file)(hookWasm(await compile(path.join(dir, "nds", "nds.wasm"))));
  return new Side(lang, "nds", M);
}

class Side {
  constructor(lang, kind, M) { this.lang = lang; this.kind = kind; this.M = M; }
  get heap() { return this.kind === "nds" ? this.M.HEAPU8 : new Uint8Array(this.M.memory.buffer); }
  f(name, ...a) {
    COV[this.kind].add(name);
    const fn = this.M["_" + name];
    if (!fn) throw new Error("no export _" + name);
    return fn(...a);
  }
  ccall(name, ret, types, args) {
    COV[this.kind].add(name);
    return this.M.ccall(name, ret, types, args);
  }
  read(p, n) { return p && n > 0 ? this.heap.slice(p, p + n) : null; }
  u32(p) { return new DataView(this.heap.buffer).getUint32(p, true); }
  put(bytes) {
    if (!bytes || !bytes.length) return 0;
    const p = this.M._malloc(bytes.length);
    this.heap.set(bytes, p);
    return p;
  }
  free(p) { if (p) this.M._free(p); }
  str(p) { return p ? this.M.UTF8ToString(p) : null; }
  // FS (em only)
  write(name, bytes) { this.M.FS.writeFile(name, bytes); }
  readFile(name) { try { return new Uint8Array(this.M.FS.readFile(name)); } catch { return null; } }
  unlink(name) { try { this.M.FS.unlink(name); } catch {} }
}

// --- Comparison ------------------------------------------------------------------

const hex = (u8, from, to) => [...u8.subarray(Math.max(0, from), Math.min(u8.length, to))]
  .map((b) => b.toString(16).padStart(2, "0")).join(" ");
const sha = (u8) => createHash("sha256").update(u8 ?? new Uint8Array(0)).digest("hex").slice(0, 12);

function diffBytes(a, b, at) {
  if (a === null && b === null) return null;
  if (a === null || b === null) return `${at}: nim ${a ? a.length + " bytes" : "null"}, rust ${b ? b.length + " bytes" : "null"}`;
  if (a.length === b.length && Buffer.from(a.buffer, a.byteOffset, a.length)
    .equals(Buffer.from(b.buffer, b.byteOffset, b.length))) return null;
  const n = Math.min(a.length, b.length);
  let i = 0;
  while (i < n && a[i] === b[i]) i++;
  let count = 0;
  for (let j = i; j < n; j++) if (a[j] !== b[j]) count++;
  return `${at}: ${a.length === b.length ? a.length : `nim ${a.length} vs rust ${b.length}`} bytes, ` +
    `first difference at byte ${i} (${count} differ in the common length); ` +
    `nim [${hex(a, i - 4, i + 12)}] rust [${hex(b, i - 4, i + 12)}]`;
}

// A packed state image: compared as header + inflated body (see the top).
class Packed {
  constructor(u8) { this.raw = u8; }
  plain() {
    const r = this.raw;
    if (r.length <= 32 || !(r[15] & 0x80)) return { packed: false, image: r };
    try { return { packed: true, head: r.slice(0, 32), body: new Uint8Array(inflateSync(r.subarray(32))) }; } catch (e) {
      return { packed: true, head: r.slice(0, 32), inflateError: String(e.message) };
    }
  }
}
const packed = (u8) => (u8 ? new Packed(u8) : null);
let deflateOnly = 0;

function diff(a, b, at = "") {
  if (a instanceof Packed && b instanceof Packed) {
    const d = diff(a.plain(), b.plain(), at + "(inflated)");
    if (!d && diffBytes(a.raw, b.raw, at)) deflateOnly++;
    return d;
  }
  if (a instanceof Uint8Array || b instanceof Uint8Array || (a === null && b === null)) {
    if ((a === null || a instanceof Uint8Array) && (b === null || b instanceof Uint8Array)) return diffBytes(a, b, at);
  }
  if (a && b && typeof a === "object" && typeof b === "object") {
    for (const k of new Set([...Object.keys(a), ...Object.keys(b)])) {
      const d = diff(a[k], b[k], at ? `${at}.${k}` : k);
      if (d) return d;
    }
    return null;
  }
  if (Object.is(a, b)) return null;
  const fmt = (v) => v instanceof Uint8Array ? `${v.length} bytes` : JSON.stringify(v);
  return `${at || "value"}: nim ${fmt(a)}, rust ${fmt(b)}`;
}

class Diff extends Error {}

class Scenario {
  constructor(name) { this.name = name; this.diffs = []; this.notes = []; this.frames = 0; this.roms = new Set(); this.pictures = new Set(); this.audioBytes = 0; this.gpuScenes = 0; this.hdFrames = 0; this.flags = new Set(); }
  // distinct pictures seen (nim's), to show the run was not a still screen
  heard(a) { if (a) this.audioBytes += a.length; }
  saw(...bufs) { const h = createHash("sha1"); for (const b of bufs) if (b) h.update(b); this.pictures.add(h.digest("hex")); }
  fail(label, d) {
    this.diffs.push(`${label}: ${d}`);
    if (!opt.keepGoing && !this.keepGoing) throw new Diff();
  }
  note(s) { this.notes.push(s); }
}

// Two objects (single modules, or bundles of them) driven in lockstep.
class Pair {
  constructor(sc, n, r) { this.sc = sc; this.n = n; this.r = r; }
  do(label, f) {
    const run = (s) => {
      try { return f(s); } catch (e) {
        if (e instanceof Diff || e instanceof Skip) throw e;
        return { threw: String(e?.message ?? e).slice(0, 200) };
      }
    };
    const a = run(this.n), b = run(this.r);
    const d = diff(a, b);
    if (d) this.sc.fail(label, d);
    return a;
  }
  both(f) { return [f(this.n), f(this.r)]; }
}

// --- Input scripts ---------------------------------------------------------------

// [frame mod period, button, hold frames]
const PAD = [[0, "start", 6], [40, "a", 6], [80, "down", 20], [120, "a", 6], [150, "right", 15],
  [200, "b", 6], [215, "up", 10], [230, "a", 6]];
const PAD2 = [[17, "a", 8], [60, "left", 12], [97, "start", 6], [140, "b", 6], [181, "a", 6], [210, "down", 9]];
const PERIOD = 240;
const inputsAt = (f, script = PAD) => {
  const m = f % PERIOD, out = [];
  for (const [at, key, hold] of script) {
    if (m === at) out.push([key, 1]);
    if (m === at + hold) out.push([key, 0]);
  }
  return out;
};
const GB_IDS = { up: 0, down: 1, left: 2, right: 3, a: 4, b: 5, select: 6, start: 7, l: 8, r: 9 };
const DS_IDS = { a: 0, b: 1, select: 2, start: 3, right: 4, left: 5, up: 6, down: 7, r: 8, l: 9, x: 10, y: 11 };
const heldBits = (f, script) => {
  let bits = 0;
  for (const [at, key, hold] of script) {
    const m = f % PERIOD;
    if (m >= at && m < at + hold) bits |= 1 << GB_IDS[key];
  }
  return bits;
};

function prng(seed) {
  let x = seed >>> 0 || 1;
  return () => { x ^= x << 13; x >>>= 0; x ^= x >>> 17; x ^= x << 5; x >>>= 0; return x; };
}
const noise = (n, seed) => { const r = prng(seed); const b = new Uint8Array(n); for (let i = 0; i < n; i++) b[i] = r() & 255; return b; };

// WEBDIFF_SELFTEST=1: the Rust side alone gets an extra A press at frame
// 100 of every run, so every scenario that reaches it must report it.
const SELFTEST = !!process.env.WEBDIFF_SELFTEST;

// --- GB/GBC/GBA helpers ----------------------------------------------------------------

const SYS = {
  gb: { ext: ".gb", w: 160, h: 144 },
  gbc: { ext: ".gbc", w: 160, h: 144 },
  gba: { ext: ".gba", w: 240, h: 160 },
};
const sysOf = (role) => (romPath(role).endsWith(".gba") ? "gba" : romPath(role).endsWith(".gbc") ? "gbc" : "gb");

async function emPair(sc) { return new Pair(sc, await loadEm("nim"), await loadEm("rust")); }

function emBoot(p, role, { sav = null, files = {}, bytes = null, name = null } = {}) {
  const sys = sysOf(role);
  const rname = name ?? "rom" + SYS[sys].ext;
  const romb = bytes ?? rom(role);
  p.sc.roms.add(bytes ? `${path.basename(romPath(role))} (patched)` : path.basename(romPath(role)));
  setClock(0);
  p.do(`boot ${role}`, (s) => {
    s.write(rname, romb);
    s.unlink("rom.sav");
    if (sav) s.write("rom.sav", sav);
    for (const [k, v] of Object.entries(files)) s.write(k, v);
    s.ccall("initFromEmscripten", null, ["string"], [rname]);
    return emProbe(s, sys);
  });
  return sys;
}

function emAudio(s) {
  const n = s.f("getAudioBufferLen");
  const a = n ? s.read(s.f("getAudioBufferPtr"), n * 4) : null;
  s.f("clearAudioBuffer");
  return a;
}

function emObs(s, sys) {
  const { w, h } = SYS[sys];
  const gp = s.f("wasm_game_fb_ptr");
  return { fb: s.read(s.f("wasm_native_fb_ptr"), w * h * 2), game: gp ? s.read(gp, w * h * 2) : null, audio: emAudio(s) };
}

const FLAG_NAMES = ["stopped", "rumble", "tilt", "camera", "mp2k available", "HLE audio active", "SGB active",
  "SGB border", "SGB border gen", "SGB backdrop", "awaiting link", "clip history"];

// Everything readable about the solo core, for the periodic probe.
function emProbe(s, sys) {
  const { w, h } = SYS[sys];
  const o = {};
  o.dims = [s.f("wasm_out_w"), s.f("wasm_out_h"), s.f("wasm_panel_gbc")];
  o.flags = [s.f("isStopped"), s.f("wasm_rumble"), s.f("wasm_cart_has_tilt"), s.f("wasm_cart_has_camera"),
    s.f("wasm_mp2k_available"), s.f("wasm_hle_audio_active"), s.f("wasm_sgb_active"), s.f("wasm_sgb_border"),
    s.f("wasm_sgb_border_gen"), s.f("wasm_sgb_backdrop"), s.f("gba_awaiting_link"), s.f("clip_history_frames")];
  const bp = s.f("wasm_sgb_border_ptr");
  o.border = bp ? s.read(bp, 256 * 224 * 2) : null;
  const fp = s.f("wasm_fb_ptr");
  o.rgba = fp ? s.read(fp, w * h * 4) : null;
  const gp = s.f("wasm_glow_sample", 32, 18, 0, 0, 0, 0, 0);
  o.glow = gp ? s.read(gp, 32 * 18 * 4) : null;
  const gp2 = s.f("wasm_glow_sample", 17, 9, 1, 0xffd0f8e0, 0xff70c088, 0xff566834, 0xff201808);
  o.glowShades = gp2 ? s.read(gp2, 17 * 9 * 4) : null;
  o.glowZero = s.f("wasm_glow_sample", 0, 5, 0, 0, 0, 0, 0);
  const lp = s.f("wasm_color_lut_ptr");
  o.lut = lp ? sha(s.read(lp, 0x8000 * 4)) : null;
  o.printer = [s.f("printer_poll"), s.f("printer_take")];
  const pl = s.f("printer_log_len");
  const pp = s.f("printer_log_ptr");
  o.printerLog = pl ? s.read(pp, pl * 2) : !!pp;
  const pt = s.f("printer_take_ptr");
  o.printerTake = pt ? "nonnil" : null;
  if (sys === "gba") o.ew = [0, 1, 0x100, 0x800, 0x3fffe, 0x3ffff, 0x40000, -1].map((x) => s.f("wasm_ew16", x));
  const n = s.f("wasm_state_plain_size");
  o.state = n ? s.read(s.f("wasm_state_data"), n) : null;
  return o;
}

// Frames [from, to): input script, one tick each, every output compared.
function emRun(p, sys, from, to, { tick = "loop", script = PAD, label = "frame", probeEvery = 60, each = null } = {}) {
  for (let f = from; f < to; f++) {
    setClock(f);
    p.do(`${label} ${f}`, (s) => {
      for (const [key, down] of inputsAt(f, script)) s.f("setInput", GB_IDS[key], down);
      if (SELFTEST && f === 100 && s.lang === "rust") s.f("setInput", GB_IDS.a, 1);
      if (each) each(s, f);
      if (tick === "loop") s.f("loop_tick");
      else if (tick === "bench") s.f("benchFrames", 1);
      else s.f("runahead_tick", typeof tick === "function" ? tick(f) : tick);
      const o = emObs(s, sys);
      if (s.lang === "nim") { p.sc.saw(o.fb); p.sc.heard(o.audio); }
      if (probeEvery && f % probeEvery === probeEvery - 1) {
        o.probe = emProbe(s, sys);
        if (s.lang === "nim") o.probe.flags.forEach((v, i) => { if (v) p.sc.flags.add(FLAG_NAMES[i]); });
      }
      return o;
    });
    p.sc.frames++;
  }
}

const emRelease = (s) => { for (let i = 0; i < 10; i++) s.f("setInput", i, 0); };

// Raw bytes (to load); the harness wraps packed ones in Packed to compare.
function emState(s, plain = false) {
  const n = s.f(plain ? "wasm_state_plain_size" : "wasm_state_size");
  return n ? s.read(s.f("wasm_state_data"), n) : null;
}
const emPacked = (s) => packed(emState(s));

function emLoad(s, bytes, keep = 0) {
  let p = 0;
  if (bytes && bytes.length) p = s.put(bytes);
  const ok = s.f("wasm_load_state", p, bytes ? bytes.length : 0, keep);
  s.free(p);
  return { ok, kind: s.f("wasm_state_error_kind"), err: s.str(s.f("wasm_state_error")) };
}

// --- DS helpers --------------------------------------------------------------------

const DSW = 256, DSH = 192, DSFB = DSW * DSH * 2;
async function ndsPair(sc) { return new Pair(sc, await loadNds("nim"), await loadNds("rust")); }

function ndsBoot(p, role, { save = null, fw = null, useLoad = false } = {}) {
  const romb = rom(role);
  p.sc.roms.add(path.basename(romPath(role)));
  setClock(0);
  return p.do(`boot ${role}`, (s) => {
    let ok;
    if (useLoad) {
      const rp = s.put(romb);
      const fp = s.put(fw);
      ok = s.f("nds_load", rp, romb.length, 0, 0, 0, 0, fp, fw ? fw.length : 0);
      s.free(rp); s.free(fp);
    } else {
      const rp = s.f("nds_rom_alloc", romb.length);
      s.heap.set(romb, rp);
      const fp = s.put(fw), sp = s.put(save);
      ok = s.f("nds_boot", 0, 0, 0, 0, fp, fw ? fw.length : 0, sp, save ? save.length : 0);
      s.free(fp); s.free(sp);
    }
    return { ok, probe: ndsProbe(s) };
  });
}

function ndsAudio(s) {
  const n = s.f("nds_audio_frames");
  const a = n ? s.read(s.f("nds_audio_ptr"), n * 8) : null;
  s.f("nds_audio_clear");
  return a;
}

function ndsObs(s, hd = false) {
  const o = { top: s.read(s.f("nds_fb555_top"), DSFB), bottom: s.read(s.f("nds_fb555_bottom"), DSFB),
    audio: ndsAudio(s), fc: s.f("nds_frame_count"), off: s.f("nds_powered_off") };
  if (hd) {
    const k = s.f("nds_hd_scale");
    o.k = k;
    const t = s.f("nds_hd_fb555_top"), b = s.f("nds_hd_fb555_bottom");
    o.hdTop = t ? s.read(t, DSFB * k * k) : null;
    o.hdBottom = b ? s.read(b, DSFB * k * k) : null;
  }
  return o;
}

function ndsGpuObs(s) {
  const o = { frames: s.f("nds_gpu_frames"), cpu: s.f("nds_gpu_frame_cpu"), current: s.f("nds_gpu_current"),
    epoch: s.f("nds_gpu_epoch") >>> 0 };
  const sl = s.f("nds_gpu_scene_len");
  o.scene = s.read(s.f("nds_gpu_scene"), sl * 4);
  const lc = s.f("nds_gpu_late_count");
  o.late = [];
  for (let i = 0; i < lc; i++) {
    o.late.push({ line: s.f("nds_gpu_late_line", i), scene: s.read(s.f("nds_gpu_late", i), s.f("nds_gpu_late_len", i) * 4) });
  }
  o.tex = s.read(s.f("nds_gpu_tex"), 0x80000);
  o.pal = s.read(s.f("nds_gpu_pal"), 0x18000);
  o.plane = s.read(s.f("nds_gpu_plane"), DSW * DSH * 16);
  o.plane2 = s.read(s.f("nds_gpu_plane2"), DSW * DSH * 16);
  o.rows = s.read(s.f("nds_gpu_rows", 0), DSH * 4);
  o.rows2 = s.read(s.f("nds_gpu_rows", 1), DSH * 4);
  o.lines = s.read(s.f("nds_gpu_lines"), DSH * 32);
  return o;
}

function ndsProbe(s, { state = true } = {}) {
  const o = { status: s.str(s.f("nds_status")), fc: s.f("nds_frame_count"), off: s.f("nds_powered_off"),
    rumble: s.f("nds_rumble"), hd: s.f("nds_hd_scale"), depth: s.f("nds_rewind_depth"), rbytes: s.f("nds_rewind_bytes") > 0 };
  o.rgbaTop = s.read(s.f("nds_fb_top"), DSW * DSH * 4);
  o.rgbaBottom = s.read(s.f("nds_fb_bottom"), DSW * DSH * 4);
  const sv = s.f("nds_save_size");
  o.save = [sv, s.f("nds_save_dirty"), s.read(s.f("nds_save_ptr"), sv)];
  const fl = s.f("nds_firmware_len");
  o.fw = [fl, s.f("nds_firmware_dirty"), s.read(s.f("nds_firmware_ptr"), fl)];
  const s2 = s.f("nds_slot2_save_len");
  o.slot2 = [s2, s.read(s.f("nds_slot2_save_ptr"), s2)];
  if (state) {
    const n = s.f("nds_state_plain_size");
    o.state = n ? s.read(s.f("nds_state_data"), n) : null;
  }
  return o;
}

const TOUCH = (f) => {
  const m = f % PERIOD;
  if (m >= 100 && m < 106) return [128, 96, 1];
  if (m >= 160 && m < 176) return [40 + (m - 160) * 10, 150 - (m - 160) * 5, 1];
  if (m === 106 || m === 176) return [0, 0, 0];
  return null;
};

function ndsRun(p, from, to, { label = "frame", script = PAD, touch = true, hd = false, gpu = false,
  probeEvery = 60, each = null, ahead = null } = {}) {
  for (let f = from; f < to; f++) {
    setClock(f);
    p.do(`${label} ${f}`, (s) => {
      for (const [key, down] of inputsAt(f, script)) s.f("nds_set_button", DS_IDS[key], down);
      if (SELFTEST && f === 100 && s.lang === "rust") s.f("nds_set_button", DS_IDS.a, 1);
      const t = touch && TOUCH(f);
      if (t) s.f("nds_set_touch", ...t);
      if (each) each(s, f);
      s.f("nds_run_frame");
      const o = ndsObs(s, hd);
      if (s.lang === "nim") { p.sc.saw(o.top, o.bottom); p.sc.heard(o.audio); if (o.hdTop) p.sc.hdFrames++; }
      if (ahead) { o.ahead = s.f("nds_runahead", ahead(f)); Object.assign(o, { aTop: s.read(s.f("nds_fb555_top"), DSFB), aBot: s.read(s.f("nds_fb555_bottom"), DSFB) }); if (hd) o.aHd = ndsObs(s, true).hdTop; }
      if (gpu) { o.gpu = ndsGpuObs(s); if (s.lang === "nim" && o.gpu.scene && o.gpu.scene.length > 64) p.sc.gpuScenes++; }
      if (probeEvery && f % probeEvery === probeEvery - 1) o.probe = ndsProbe(s);
      return o;
    });
    p.sc.frames++;
  }
}

function ndsState(s, mode) {
  const n = mode === "plain" ? s.f("nds_state_plain_size") : s.f("nds_state_size", mode === "thumb" ? 1 : 0);
  return n ? s.read(s.f("nds_state_data"), n) : null;
}
const ndsPacked = (s, mode = "packed") => packed(ndsState(s, mode));

function ndsLoad(s, bytes, keep = null) {
  const p = s.put(bytes);
  const ok = keep === null ? s.f("nds_state_load", p, bytes ? bytes.length : 0)
    : s.f("nds_state_load_keep", p, bytes ? bytes.length : 0, keep);
  s.free(p);
  return { ok, kind: s.f("nds_state_error_kind"), err: s.str(s.f("nds_state_error")) };
}

// Bad state images derived from a good one: [name, bytes].
function badStates(good, plain) {
  const flip = (b, i, x = 0xff) => { const c = b.slice(); c[i] ^= x; return c; };
  const set = (b, i, v) => { const c = b.slice(); c[i] = v; return c; };
  const enc = (s) => new TextEncoder().encode(s);
  const out = [
    ["empty", new Uint8Array(0)],
    ["one byte", new Uint8Array([0x44])],
    ["garbage 64", noise(64, 7)],
    ["garbage 4096", noise(4096, 8)],
    ["magic only", enc("DGBSTATE")],
    ["magic + garbage", (() => { const b = noise(200, 9); b.set(enc("DGBSTATE")); return b; })()],
    ["header only", good.slice(0, 32)],
    ["31 bytes", good.slice(0, 31)],
    ["truncated half", good.slice(0, good.length >> 1)],
    ["truncated -1", good.slice(0, good.length - 1)],
    ["version 9", set(good, 8, 9)],
    ["version 7", set(good, 8, 7)],
    ["core kind +1", set(good, 12, good[12] + 1)],
    ["core kind 99", set(good, 12, 99)],
    ["payload rev 99", set(good, 13, 99)],
    ["flags 0xffff", set(set(good, 14, 0xff), 15, 0xff)],
    ["rom checksum", flip(good, 16)],
    ["rom size", flip(good, 20)],
    ["payload length", flip(good, 24, 1)],
    ["payload hash", flip(good, 28)],
    ["body byte (packed)", flip(good, Math.min(good.length - 1, 40))],
    ["last byte (packed)", flip(good, good.length - 1)],
    ["plain body byte", flip(plain, Math.min(plain.length - 1, 1000))],
    ["plain last byte", flip(plain, plain.length - 1)],
    ["plain + trailing", (() => { const c = new Uint8Array(plain.length + 7); c.set(plain); return c; })()],
  ];
  return out;
}

// --- Scenarios -----------------------------------------------------------------

const scenarios = [];
const def = (name, fn, known = null) => scenarios.push({ name, fn, known });

// ---- GB / GBC / GBA ----

const EM_SYSTEMS = [["gb", "gb", 3000], ["gbc", "gbc", 3000], ["gba", "gba", 2400]];

for (const [sys, role, frames] of EM_SYSTEMS) {
  def(`${sys}/run`, async (sc) => {
    const p = await emPair(sc);
    emBoot(p, role);
    emRun(p, sys, 0, N(frames));
    p.do("printer disconnect", (s) => { s.f("printer_disconnect"); return emProbe(s, sys); });
    emRun(p, sys, N(frames), N(frames) + 60, { label: "no printer" });
  });

  def(`${sys}/run-bench+runahead`, async (sc) => {
    const p = await emPair(sc);
    emBoot(p, role);
    emRun(p, sys, 0, N(300), { tick: "bench" });
    emRun(p, sys, N(300), N(900), { tick: (f) => (f >> 5) & 3, label: "runahead" });
    p.do("benchFrames 37", (s) => { s.f("benchFrames", 37); return emObs(s, sys); });
    emRun(p, sys, N(900), N(1000));
  });

  def(`${sys}/state`, async (sc) => {
    const p = await emPair(sc);
    emBoot(p, role);
    emRun(p, sys, 0, N(600));
    p.both(emRelease);
    const [pn, pr] = p.both((s) => emState(s));
    const [qn, qr] = p.both((s) => emState(s, true));
    p.do("state packed", emPacked);
    p.do("state plain", (s) => emState(s, true));
    p.do("pack_state(plain)", (s) => {
      const plain = emState(s, true);
      const ptr = s.put(plain);
      const n = s.f("wasm_pack_state", ptr, plain.length);
      s.free(ptr);
      return packed(s.read(s.f("wasm_state_data"), n));
    });
    const t0 = N(600);
    emRun(p, sys, t0, t0 + 120, { label: "after save" });
    p.do("load own packed", (s) => emLoad(s, s === p.n ? pn : pr));
    p.do("pop after load (ring cleared)", (s) => s.f("wasm_rewind_pop"));
    emRun(p, sys, t0, t0 + 120, { label: "replay own" });
    p.do("load other's packed (cross)", (s) => emLoad(s, s === p.n ? pr : pn));
    emRun(p, sys, t0, t0 + 120, { label: "replay cross packed" });
    p.do("load other's plain (cross)", (s) => emLoad(s, s === p.n ? qr : qn, 1));
    emRun(p, sys, t0, t0 + 300, { label: "replay cross plain" });
    p.do("state after replays", emPacked);
  });

  def(`${sys}/state-errors`, async (sc) => {
    const p = await emPair(sc);
    const other = sys === "gba" ? "gba2" : sys === "gbc" ? "gbc2" : "gbc";
    emBoot(p, other);
    emRun(p, sysOf(other), 0, 60);
    const [on, or] = p.both((s) => emState(s));
    const foreign = sys === "gba" ? "gb" : "gba";
    emBoot(p, foreign);
    emRun(p, sysOf(foreign), 0, 30);
    const [fn, fr] = p.both((s) => emState(s));
    emBoot(p, role);
    emRun(p, sys, 0, N(300));
    const good = p.do("good packed", emPacked).raw;
    const plain = p.do("good plain", (s) => emState(s, true));
    p.do("null pointer", (s) => { const r = s.f("wasm_load_state", 0, 100, 0); return [r, s.f("wasm_state_error_kind"), s.str(s.f("wasm_state_error"))]; });
    p.do("negative length", (s) => { const q = s.put(good); const r = s.f("wasm_load_state", q, -5, 0); s.free(q); return [r, s.f("wasm_state_error_kind")]; });
    for (const [name, bytes] of badStates(good, plain)) {
      p.do(`load ${name}`, (s) => ({ ...emLoad(s, bytes), after: emState(s, true) }));
    }
    p.do("load other game's state", (s) => ({ ...emLoad(s, s === p.n ? on : or), after: emState(s, true) }));
    p.do("load other system's state", (s) => ({ ...emLoad(s, s === p.n ? fn : fr), after: emState(s, true) }));
    p.do("load nim's other-game state", (s) => emLoad(s, on));
    p.do("pack_state(nil)", (s) => s.f("wasm_pack_state", 0, 0));
    for (const [name, bytes] of [["garbage", noise(300, 3)], ["packed", good], ["plain", plain], ["header", plain.slice(0, 32)]]) {
      p.do(`pack_state(${name})`, (s) => {
        const q = s.put(bytes);
        const n = s.f("wasm_pack_state", q, bytes.length);
        s.free(q);
        return { bytes: packed(s.read(s.f("wasm_state_data"), n)) };
      });
    }
    emRun(p, sys, N(300), N(400), { label: "after refusals" });
  });

  def(`${sys}/battery`, async (sc) => {
    const p = await emPair(sc);
    const sizes = { gb: 0x8000, gbc: 0x8000 + 48, gba: 0x20000 + 16 };
    // pattern save (an "import"), then flush, export and re-import
    const sav = noise(sizes[sys], 0x5a5a);
    emBoot(p, role, { sav });
    const exp1 = p.do("rom.sav after boot", (s) => s.readFile("rom.sav"));
    emRun(p, sys, 0, N(900), {
      each: (s, f) => { if (f % 300 === 299) s.f("wasm_flush_save"); },
      probeEvery: 300,
    });
    const exported = p.do("flush + export", (s) => { s.f("wasm_flush_save"); return s.readFile("rom.sav"); });
    void exp1;
    emBoot(p, role, { sav: exported });
    emRun(p, sys, 0, N(300), { label: "re-imported" });
    p.do("flush after re-import", (s) => { s.f("wasm_flush_save"); return s.readFile("rom.sav"); });
    // no save at all, and a short / oversized one
    for (const [name, b] of [["none", null], ["short 100", noise(100, 1)], ["oversized", noise(sizes[sys] * 2 + 3, 2)], ["empty", new Uint8Array(0)]]) {
      emBoot(p, role, { sav: b });
      emRun(p, sys, 0, 120, { label: `sav ${name}` });
      p.do(`flush (${name})`, (s) => { s.f("wasm_flush_save"); return s.readFile("rom.sav"); });
    }
  });

  def(`${sys}/rewind`, async (sc) => {
    const p = await emPair(sc);
    p.both((s) => s.f("setRewindCapBytes", 8 << 20));
    p.both((s) => s.f("setRewindEnabled", 1));
    emBoot(p, role, { sav: sys === "gb" ? noise(0x8000, 11) : null });
    emRun(p, sys, 0, N(900));
    const strip = () => p.do("scrub generate", (s) => {
      const n = s.f("wasm_rewind_scrub_generate", 12);
      const w = s.f("wasm_rewind_scrub_thumb_w"), h = s.f("wasm_rewind_scrub_thumb_h");
      const o = { n, count: s.f("wasm_rewind_scrub_count"), w, h, thumbs: s.read(s.f("wasm_rewind_scrub_thumbs_ptr"), n * w * h * 2), samples: [] };
      for (let i = -1; i <= n; i++) {
        const sz = s.f("wasm_rewind_scrub_state_size", i);
        o.samples.push({ ago: s.f("wasm_rewind_scrub_seconds_ago", i), sz: !!sz, img: sz ? packed(s.read(s.f("wasm_state_data"), sz)) : null,
          differs: s.f("wasm_rewind_scrub_save_differs", i) });
      }
      s.f("wasm_rewind_scrub_release");
      o.released = s.f("wasm_rewind_scrub_thumbs_ptr");
      o.after = emObs(s, sys);
      return o;
    });
    strip();
    for (let i = 0; i < 40; i++) p.do(`pop ${i}`, (s) => ({ r: s.f("wasm_rewind_pop"), ...emObs(s, sys) }));
    emRun(p, sys, N(900), N(1200), { label: "after pops" });
    strip();
    p.do("commit 4", (s) => ({ r: s.f("wasm_rewind_commit", 4), ...emObs(s, sys), st: emState(s, true) }));
    p.do("commit out of range", (s) => [s.f("wasm_rewind_commit", 99), s.f("wasm_rewind_commit", -1)]);
    emRun(p, sys, N(1200), N(1400), { label: "after commit" });
    strip();
    let pops = 0;
    for (; pops < 3000; pops++) {
      const r = p.do(`drain pop ${pops}`, (s) => ({ r: s.f("wasm_rewind_pop"), fb: emObs(s, sys).fb }));
      if (!r.r) break;
    }
    sc.note(`rewind drained after ${pops} pops`);
    emRun(p, sys, N(1400), N(1500), { label: "after drain" });
    p.both((s) => { s.f("setRewindEnabled", 0); s.f("setRewindEnabled", 1); });
    p.do("pop with fresh ring", (s) => s.f("wasm_rewind_pop"));
    emRun(p, sys, N(1500), N(1700), { label: "fresh ring" });
    strip();
    p.both((s) => s.f("setRewindEnabled", 0));
    p.do("disabled", (s) => [s.f("wasm_rewind_pop"), s.f("wasm_rewind_scrub_generate", 5), s.f("wasm_rewind_commit", 0)]);
    emRun(p, sys, N(2100), N(2200), { label: "rewind off" });
  });

  def(`${sys}/clip`, async (sc) => {
    const p = await emPair(sc);
    p.both((s) => s.f("setClipCapBytes", 6 << 20));
    emBoot(p, role);
    emRun(p, sys, 0, N(1500));
    const strip = (label) => p.do(label, (s) => {
      const n = s.f("clip_scrub_generate", 9);
      const w = s.f("clip_scrub_thumb_w"), h = s.f("clip_scrub_thumb_h");
      const o = { n, count: s.f("clip_scrub_count"), w, h, hist: s.f("clip_history_frames"),
        thumbs: s.read(s.f("clip_scrub_thumbs_ptr"), n * w * h * 2), ago: [] };
      for (let i = -1; i <= n; i++) o.ago.push(s.f("clip_scrub_frames_ago", i));
      s.f("clip_scrub_release");
      return o;
    });
    strip("clip strip");
    const replay = (label, start, end, { abortAt = -1, turboAt = -1 } = {}) => {
      const r = p.do(`${label} begin(${start},${end})`, (s) => ({ n: s.f("clip_begin", start, end), ...emObs(s, sys) }));
      for (let i = 0; i < 5000; i++) {
        const t = p.do(`${label} tick ${i}`, (s) => {
          if (i === turboAt) { s.f("wasm_set_turbo", 1); s.f("wasm_set_slowmo", 1); s.f("setInput", 4, 1); }
          if (i === abortAt) { s.f("clip_abort"); return { aborted: true, ...emObs(s, sys) }; }
          return { t: s.f("clip_tick"), ...emObs(s, sys) };
        });
        if (t.aborted || t.t < 0) break;
      }
      return r;
    };
    replay("clip", 900, 300);
    emRun(p, sys, N(1500), N(1600), { label: "after clip" });
    replay("clip abort", 400, 0, { abortAt: 77 });
    emRun(p, sys, N(1600), N(1700), { label: "after abort" });
    replay("clip speed held", 200, 100, { turboAt: 10 });
    p.both((s) => { s.f("wasm_set_turbo", 0); s.f("wasm_set_slowmo", 0); s.f("setInput", 4, 0); });
    emRun(p, sys, N(1700), N(1800), { label: "after held speed" });
    p.do("clip bad ranges", (s) => [s.f("clip_begin", 10, 10), s.f("clip_begin", 5, 50), s.f("clip_begin", -5, -10),
      s.f("clip_tick"), s.f("clip_begin", 99999, 0)]);
    for (let i = 0; i < 5000; i++) { const t = p.do(`drain ${i}`, (s) => s.f("clip_tick")); if (t < 0) break; }
  });

  // What the deflate encoder changes: how much history a byte cap holds.
  def(`${sys}/rewind+clip-cap`, async (sc) => {
    const p = await emPair(sc);
    p.both((s) => { s.f("setRewindCapBytes", sys === "gba" ? 3000000 : 300000); s.f("setClipCapBytes", 150000); });
    emBoot(p, role);
    emRun(p, sys, 0, N(1500), { probeEvery: 0 });
    const [cn, cr] = p.both((s) => [s.f("clip_history_frames"), s.f("wasm_rewind_scrub_generate", 1000)]);
    const pops = p.both((s) => { let k = 0; while (k < 5000 && s.f("wasm_rewind_pop")) k++; return k; });
    sc.note(`clip history frames nim ${cn[0]} rust ${cr[0]}; rewind thumbs nim ${cn[1]} rust ${cr[1]}; pops to empty nim ${pops[0]} rust ${pops[1]}`);
    p.do("history under the caps", () => 0);
    if (cn[0] !== cr[0] || pops[0] !== pops[1]) sc.fail("history under the caps", `clip ${cn[0]}/${cr[0]} frames, rewind ${pops[0]}/${pops[1]} pops (nim/rust)`);
  }, "the encoders' packed sizes differ, so a byte cap holds a different amount of history");

  def(`${sys}/settings`, async (sc) => {
    const p = await emPair(sc);
    emBoot(p, role);
    emRun(p, sys, 0, N(300));
    const win = (label, set, unset, n = 120) => {
      p.do(`${label} on`, (s) => { set(s); return emProbe(s, sys); });
      const t = sc.frames;
      emRun(p, sys, t, t + N(n), { label, probeEvery: 40 });
      if (unset) p.do(`${label} off`, (s) => { unset(s); return emProbe(s, sys); });
    };
    win("color correction off", (s) => s.f("wasm_set_color_correction", 0), (s) => s.f("wasm_set_color_correction", 1));
    win("lcd response", (s) => s.f("wasm_set_lcd_response", 1), null);
    win("lcd response + no correction", (s) => s.f("wasm_set_color_correction", 0), (s) => { s.f("wasm_set_lcd_response", 0); s.f("wasm_set_color_correction", 1); });
    win("turbo", (s) => s.f("wasm_set_turbo", 1), (s) => s.f("wasm_set_turbo", 0));
    win("turbo + pitch correct", (s) => { s.f("wasm_set_turbo", 1); s.f("wasm_set_pitch_correct_ff", 1); },
      (s) => { s.f("wasm_set_turbo", 0); }, 240);
    win("pitch correct at 1x", () => {}, (s) => s.f("wasm_set_pitch_correct_ff", 0));
    win("slowmo", (s) => s.f("wasm_set_slowmo", 1), (s) => s.f("wasm_set_slowmo", 0));
    win("silent", (s) => s.f("wasm_set_audio_silent", 1), (s) => s.f("wasm_set_audio_silent", 0));
    for (const bits of [1, 2, 4, 8, 16, 32, 0x15, 0x3f]) {
      win(`channel mutes ${bits}`, (s) => s.f("wasm_set_channel_mutes", bits), (s) => s.f("wasm_set_channel_mutes", 0), 60);
    }
    win("fifo interp off", (s) => s.f("wasm_set_fifo_interp", 0), (s) => s.f("wasm_set_fifo_interp", 1));
    win("mp2k hle", (s) => s.f("wasm_set_mp2k_hle", 1), null, 400);
    win("mp2k hle + fifo off", (s) => s.f("wasm_set_fifo_interp", 0), (s) => { s.f("wasm_set_mp2k_hle", 0); s.f("wasm_set_fifo_interp", 1); });
    win("tilt", (s) => s.f("wasm_set_tilt", 0.5, -0.25), (s) => s.f("wasm_set_tilt", 0, 0), 30);
    // settings that survive a reboot
    p.both((s) => { s.f("wasm_set_channel_mutes", 5); s.f("wasm_set_audio_silent", 0); s.f("wasm_set_mp2k_hle", 1); s.f("wasm_set_fifo_interp", 0); });
    emBoot(p, role);
    emRun(p, sys, 0, N(400), { label: "rebooted with settings" });
  });

  def(`${sys}/cheats`, async (sc) => {
    const p = await emPair(sc);
    emBoot(p, role);
    p.do("cheats before any core", () => null);
    emRun(p, sys, 0, N(400));
    const lists = sys === "gba" ? [
      "[x] cb 8-bit\n32000100 00AB\n\n[x] cb 16-bit\n82000102 BEEF\n",
      "[x] raw par\n02000110 12345678\n\n[ ] off\n32000120 0011\n\n[x] bad\nZZZZ-1234\n\n[x] short\n1234\n",
      "[x] encrypted gs\n9A3C4E21 7BD0F3A8\n\n[x] mixed\n32000100 00CD\nnot a code\n\n[x]\n\n[x] spaces\n  82000104   1234  \n",
      "[x] cond\nD2000100 00CD\n32000106 0077\n",
      "",
    ] : [
      "[x] gs\n01ABC0C1\n\n[x] gs2\n01CDC1C1\n",
      "[x] gg\n00A-17B-C49\n\n[x] gg6\n3E0-14F\n\n[ ] off gs\n01FFC2C1\n\n[x] bad\nXYZ-QQQ\n",
      "[x] mixed\n01ABC0C1\n00A-17B-C49\nnonsense\n\n[X] upper\n01EEC3C1\n\n[x]\n",
      "",
    ];
    // a fuzz list: random lines of plausible shapes, all disabled
    const r = prng(77);
    let fuzz = "";
    for (let i = 0; i < 60; i++) {
      const h = (n) => Array.from({ length: n }, () => "0123456789ABCDEF"[r() & 15]).join("");
      const shapes = [h(8) + " " + h(8), h(8) + " " + h(4), h(8), h(3) + "-" + h(3) + "-" + h(3), h(3) + "-" + h(3), h(12), h(8) + h(8)];
      fuzz += `[ ] f${i}\n${shapes[r() % shapes.length]}\n\n`;
    }
    lists.splice(lists.length - 1, 0, fuzz);
    let t = N(400);
    for (const [i, text] of lists.entries()) {
      p.do(`load_cheats ${i}`, (s) => ({ err: s.ccall("load_cheats", "string", ["string"], [text]), probe: emProbe(s, sys) }));
      emRun(p, sys, t, t + 90, { label: `cheats ${i}`, probeEvery: 30 });
      t += 90;
    }
  });
}

def("gba/peripherals", async (sc) => {
  const p = await emPair(sc);
  emBoot(p, "gbarumble");
  emRun(p, "gba", 0, N(600), { probeEvery: 20 });
  const base = rom("gbaedge");
  const withCode = (code) => { const b = base.slice(); b.set(new TextEncoder().encode(code), 0xac); return b; };
  for (const code of ["KYGE", "RZWE", "U3IE"]) {
    emBoot(p, "gbaedge", { bytes: withCode(code), name: `rom${code}.gba` });
    emRun(p, "gba", 0, N(240), { label: code, probeEvery: 40,
      each: (s, f) => s.f("wasm_set_tilt", Math.sin(f / 20) * 1.3, Math.cos(f / 33) * 0.7) });
  }
});

def("gb/peripherals", async (sc) => {
  const p = await emPair(sc);
  const base = rom("gblink");
  const withType = (t) => { const b = base.slice(); b[0x147] = t; return b; };
  for (const [t, name] of [[0x1c, "mbc5 rumble"], [0x22, "mbc7"], [0xfc, "camera"]]) {
    emBoot(p, "gblink", { bytes: withType(t), name: `rom${t}.gb` });
    p.do(`${name} camera attach`, (s) => {
      const n = s.f("wasm_camera_attach");
      const fp = s.f("wasm_camera_frame_ptr");
      if (fp && n) s.heap.set(noise(n, t), fp);
      return { n, fp: !!fp, probe: emProbe(s, "gb") };
    });
    emRun(p, "gb", 0, N(240), { label: name, probeEvery: 40,
      each: (s, f) => s.f("wasm_set_tilt", Math.sin(f / 20) * 1.3, Math.cos(f / 33) * 0.7) });
  }
});

def("gb/sgb", async (sc) => {
  const p = await emPair(sc);
  p.both((s) => s.f("wasm_sgb_enable", 1));
  for (const role of ["gb", "sgb"]) {
    emBoot(p, role);
    emRun(p, "gb", 0, N(900), { label: role, probeEvery: 30 });
    p.both((s) => s.f("wasm_sgb_border_show", 0));
    emRun(p, "gb", N(900), N(1000), { label: `${role} border hidden`, probeEvery: 20 });
    p.both((s) => s.f("wasm_sgb_border_show", 1));
  }
  p.both((s) => s.f("wasm_sgb_enable", 0));
  emBoot(p, "gb");
  emRun(p, "gb", 0, N(200), { label: "sgb off", probeEvery: 50 });
});

def("gb/lcd-response", async (sc) => {
  const p = await emPair(sc);
  p.both((s) => s.f("wasm_set_lcd_response", 1));
  emBoot(p, "gbaflick");
  emRun(p, "gb", 0, N(600), { probeEvery: 100 });
});

def("gbagsun/hle-audio", async (sc) => {
  const p = await emPair(sc);
  p.both((s) => s.f("wasm_set_mp2k_hle", 1));
  emBoot(p, "gbagsun");
  emRun(p, "gba", 0, N(1500), { probeEvery: 100 });
  p.both((s) => s.f("wasm_set_mp2k_hle", 0));
  emRun(p, "gba", N(1500), N(1800), { label: "hle off" });
});

def("gba/oldstates", async (sc) => {
  const p = await emPair(sc);
  emBoot(p, "oldgba");
  emRun(p, "gba", 0, 60);
  const dir = path.dirname(romPath("oldgba"));
  for (const f of ["oldstate-halt-asleep", "oldstate-halt-handler", "oldstate-intrwait-asleep", "oldstate-intrwait-handler", "oldstate-lz77-mid"]) {
    const file = path.join(dir, f + ".state");
    if (!existsSync(file)) continue;
    const b = new Uint8Array(readFileSync(file));
    p.do(`load ${f}`, (s) => emLoad(s, b));
    emRun(p, "gba", 0, 120, { label: f, probeEvery: 60 });
  }
});

if (opt.gbaBios) {
  def("gba/real-bios", async (sc) => {
    const p = await emPair(sc);
    const bios = new Uint8Array(readFileSync(opt.gbaBios));
    for (const [mode, run] of [[1, 1], [2, 1], [1, 0], [0, 1]]) {
      p.both((s) => { s.f("wasm_set_gba_bios_mode", mode); s.f("wasm_set_gba_run_bios", run); });
      p.do(`bios identity mode ${mode}`, (s) => {
        s.write("bios.bin", bios);
        const q = s.M._malloc(8);
        s.f("rollback_bios_identity", q);
        const r = [s.u32(q), s.u32(q + 4)];
        s.M._free(q);
        return r;
      });
      emBoot(p, "gba", { files: { "bios.bin": bios } });
      emRun(p, "gba", 0, N(400), { label: `mode ${mode} run ${run}`, probeEvery: 100 });
    }
  });
}

def("em/rom-errors", async (sc) => {
  const cases = [
    ["empty .gba", "rom.gba", new Uint8Array(0)],
    ["empty .gb", "rom.gb", new Uint8Array(0)],
    ["garbage .gba", "rom.gba", noise(100, 4)],
    ["garbage .gb 0x150", "rom.gb", noise(0x150, 5)],
    ["garbage .gbc 64K", "rom.gbc", noise(0x10000, 6)],
    ["truncated gba 32K", "rom.gba", () => rom("gba").slice(0, 0x8000)],
    ["truncated gb 16K", "rom.gb", () => rom("gb").slice(0, 0x4000)],
    ["gb header only", "rom.gb", () => rom("gb").slice(0, 0x150)],
    ["unknown extension", "rom.bin", () => rom("gbarumble")],
  ];
  for (const [name, file, bytes] of cases) {
    const p = await emPair(sc);
    const b = typeof bytes === "function" ? bytes() : bytes;
    p.do(`${name}: init`, (s) => {
      if (b) s.write(file, b);
      s.ccall("initFromEmscripten", null, ["string"], [file]);
      return "ok";
    });
    const sys = file.endsWith(".gb") || file.endsWith(".gbc") ? "gb" : "gba";
    for (let f = 0; f < 10; f++) p.do(`${name}: frame ${f}`, (s) => { s.f("loop_tick"); return emObs(s, sys); });
    p.do(`${name}: probe`, (s) => emProbe(s, sys));
    p.do(`${name}: state`, (s) => [emPacked(s), s.f("wasm_rewind_pop")]);
  }
  // no core at all
  const p = await emPair(sc);
  p.do("no core", (s) => ({
    tick: (s.f("loop_tick"), s.f("runahead_tick", 2), s.f("benchFrames", 3), 0),
    probe: emProbe(s, "gb"), state: emPacked(s), load: emLoad(s, noise(100, 1)),
    cheats: s.ccall("load_cheats", "string", ["string"], ["[x] a\n01ABC0C1\n"]),
    clip: [s.f("clip_begin", 10, 0), s.f("clip_tick"), s.f("clip_scrub_generate", 4)],
    rewind: [s.f("wasm_rewind_pop"), s.f("wasm_rewind_scrub_generate", 3), s.f("wasm_rewind_commit", 0)],
    link: [s.f("link_fb_ptr", 0), s.f("rollback_fb_ptr"), s.f("rollback_head"), s.f("rollback_confirmed"),
      s.f("rollback_transfers"), s.f("rollback_exit_to_single"), s.f("netlink_tick"), s.f("netlink_stalled"),
      s.str(s.f("netlink_error_msg")), s.str(s.f("netlink_debug")), s.f("netlink_attach", 1, 0)],
    misc: [s.f("wasm_camera_attach"), s.f("wasm_camera_frame_ptr"), s.f("wasm_game_fb_ptr"), s.f("wasm_native_fb_ptr"), s.f("wasm_fb_ptr")],
    setters: (s.f("wasm_set_turbo", 1), s.f("wasm_set_pitch_correct_ff", 1), s.f("wasm_set_tilt", 1, 1), s.f("wasm_flush_save"),
      s.f("printer_disconnect"), s.f("link_exit"), s.f("rollback_exit"), s.f("netlink_exit"), s.f("clip_abort"), 0),
  }));
});

// Nim raises out of initFromEmscripten (new_gba cannot read the file) and
// leaves stateKind on the new machine with no core behind it; the port's
// PORT note in init_from_emscripten leaves no core. Every difference listed.
def("em/rom-missing-file", async (sc) => {
  sc.keepGoing = true;
  for (const [ext, prev] of [[".gba", null], [".gb", null], [".gba", "gba"], [".gb", "gb"]]) {
    const p = await emPair(sc);
    if (prev) { emBoot(p, prev); emRun(p, sysOf(prev), 0, 30, { label: `${prev} before` }); }
    p.do(`missing ${ext} after ${prev}: init`, (s) => { s.ccall("initFromEmscripten", null, ["string"], ["nope" + ext]); return "ok"; });
    const sys = ext === ".gb" ? "gb" : "gba";
    p.do(`missing ${ext} after ${prev}: probe`, (s) => { const o = emProbe(s, sys); delete o.state; return o; });
    for (let f = 0; f < 3; f++) p.do(`missing ${ext} after ${prev}: frame ${f}`, (s) => { s.f("loop_tick"); return emObs(s, sys); });
  }
}, "Nim raises out of initFromEmscripten on an unreadable ROM path and keeps a half-switched session; Rust (PORT note) leaves no core");

// ---- Link modes ----

function linkScenario(name, role, frames) {
  def(name, async (sc) => {
    const p = await emPair(sc);
    const sys = sysOf(role);
    const ext = SYS[sys].ext;
    const { w, h } = SYS[sys];
    sc.roms.add(path.basename(romPath(role)));
    // a solo session first: link_init must tear it down
    emBoot(p, role);
    emRun(p, sys, 0, 60);
    p.do("link_init", (s) => {
      s.write("p1" + ext, rom(role));
      s.write("p2" + ext, rom(role));
      return s.ccall("link_init", "number", ["string", "string"], ["p1" + ext, "p2" + ext]);
    });
    if (sys !== "gba") p.both((s) => s.f("link_set_shades", 1, 1, 0xffd0f8e0, 0xff70c088, 0xff566834, 0xff201808));
    p.do("link_set_shades bad player", (s) => { s.f("link_set_shades", 2, 1, 0, 0, 0, 0); s.f("link_set_shades", -1, 1, 0, 0, 0, 0); return 0; });
    for (let f = 0; f < N(frames); f++) {
      setClock(f);
      p.do(`link frame ${f}`, (s) => {
        for (const [k, d] of inputsAt(f, PAD)) s.f("link_input", 0, GB_IDS[k], d);
        for (const [k, d] of inputsAt(f, PAD2)) s.f("link_input", 1, GB_IDS[k], d);
        if (f === 5) { s.f("link_input", 2, 4, 1); s.f("link_input", 0, 99, 1); }
        s.f("link_tick");
        const o = { p0: s.read(s.f("link_fb_ptr", 0), w * h * 4), p1: s.read(s.f("link_fb_ptr", 1), w * h * 4),
          bad: s.f("link_fb_ptr", 2), audio: emAudio(s) };
        if (f % 120 === 119) o.flags = [s.f("rollback_transfers"), s.f("wasm_native_fb_ptr"), s.f("clip_history_frames")];
        if (s.lang === "nim") sc.saw(o.p0, o.p1);
        return o;
      });
      sc.frames++;
    }
    p.do("link_exit", (s) => { s.f("link_exit"); return { s1: s.readFile("p1.sav"), s2: s.readFile("p2.sav"), fb: s.f("link_fb_ptr", 0) }; });
    emBoot(p, role);
    emRun(p, sys, 0, 60, { label: "solo after link" });
  });
}
linkScenario("gb/link2p", "gblink", 900);
linkScenario("gb/link2p-game", "gb", 900);
linkScenario("gbc/link2p-game", "gbc", 600);
linkScenario("gba/link2p", "gbalink", 900);
linkScenario("gba/link2p-game", "gba", 600);

function rollbackScenario(name, role, frames, { biosHle = false } = {}) {
  def(name, async (sc) => {
    const p = await emPair(sc);
    const sys = sysOf(role);
    const ext = SYS[sys].ext;
    const { w, h } = SYS[sys];
    emBoot(p, role);
    emRun(p, sys, 0, 120);
    const [stn, str] = p.both((s) => emState(s));
    const out = (s) => s.M._malloc(16);
    p.both((s) => s.f("rollback_set_bios_hle", biosHle ? 1 : 0));
    p.do("rollback_init", (s) => {
      s.write("rb1" + ext, rom(role));
      s.write("rb2" + ext, rom(role));
      const bad = s.ccall("rollback_init", "number", ["string", "string", "number", "number"], ["rb1" + ext, "rb2" + ext, 2, 1.7e9]);
      const ok = s.ccall("rollback_init", "number", ["string", "string", "number", "number"], ["rb1" + ext, "rb2" + ext, 0, 1767268800]);
      s.f("rollback_set_sync_every", 30);
      const q = s.put(s === p.n ? stn : str);
      const n = (s === p.n ? stn : str).length;
      const loads = [s.f("rollback_load_state", 1, q, n), s.f("rollback_load_state", 2, q, n), s.f("rollback_load_state", 0, 0, 0)];
      s.free(q);
      const g = s.put(noise(500, 3));
      loads.push(s.f("rollback_load_state", 0, g, 500));
      s.free(g);
      const o = out(s);
      s.f("core_id", o);
      const id = [s.u32(o), s.u32(o + 4)];
      s.f("rollback_bios_identity", o);
      const bios = [s.u32(o), s.u32(o + 4)];
      s.M._free(o);
      return { bad, ok, loads, id, bios, head: s.f("rollback_head"), conf: s.f("rollback_confirmed") };
    });
    const remote = (f) => heldBits(f + 37, PAD2);
    // late stretches: past the 12-frame window the session stalls, then a
    // burst of inputs makes it replay many frames at once
    const delay = (f) => (f % 300 < 150 ? 4 : f % 300 < 220 ? 9 : 20);
    const sent = [];
    for (let f = 0; f < N(frames); f++) {
      setClock(f);
      p.do(`rollback frame ${f}`, (s) => {
        const o = {};
        // the peer's inputs arrive `delay` frames late, in order
        const upto = f - delay(f);
        if (!s.fed) s.fed = 0;
        while (s.fed <= upto) { s.f("rollback_feed", s.fed, remote(s.fed)); s.fed++; }
        if (f === 50) s.f("rollback_feed", -3, 1);
        o.t = s.f("rollback_tick", heldBits(f, PAD));
        if (o.t < 0) sc.stalls = (sc.stalls ?? 0) + (s.lang === "nim");
        o.head = s.f("rollback_head"); o.conf = s.f("rollback_confirmed"); o.xfers = s.f("rollback_transfers");
        o.fb = s.read(s.f("rollback_fb_ptr"), w * h * 4);
        if (s.lang === "nim") sc.saw(o.fb);
        o.audio = emAudio(s);
        const q = s.M._malloc(16);
        o.sync = [];
        while (s.f("rollback_sync_poll", q)) o.sync.push([s.u32(q), s.u32(q + 4), s.u32(q + 8)]);
        if (f % 60 === 59) {
          o.fp = [s.f("rollback_fingerprint_live", q), s.u32(q), s.u32(q + 4)];
          const n0 = s.f("rollback_dump_size", 0);
          o.dump0 = s.read(s.f("rollback_dump_data"), n0);
          const n1 = s.f("rollback_dump_packed", 1);
          o.dump1 = packed(s.read(s.f("rollback_dump_data"), n1));
          o.dumpBad = s.f("rollback_dump_size", 2);
        }
        s.M._free(q);
        if (f % 90 === 30) { s.f("wasm_set_turbo", 1); s.f("wasm_set_pitch_correct_ff", 1); s.f("wasm_set_channel_mutes", 2); }
        if (f % 90 === 60) { s.f("wasm_set_turbo", 0); s.f("wasm_set_channel_mutes", 0); }
        return o;
      });
      sent.push(f);
      sc.frames++;
    }
    sc.note(`${sc.stalls ?? 0} stalled ticks`);
    p.do("exit to single", (s) => ({ r: s.f("rollback_exit_to_single"), fb: s.f("rollback_fb_ptr"), probe: emProbe(s, sys) }));
    emRun(p, sys, 0, 120, { label: "solo after rollback" });
    p.do("rollback_init again + exit", (s) => {
      const ok = s.ccall("rollback_init", "number", ["string", "string", "number", "number"], ["rb1" + ext, "rb2" + ext, 1, 12345]);
      for (let i = 0; i < 20; i++) s.f("rollback_tick", 0);
      const r = [ok, s.f("rollback_head"), s.f("rollback_confirmed")];
      s.f("rollback_exit");
      return { r, after: [s.f("rollback_head"), s.f("rollback_tick", 0)], s1: s.readFile("rb1.sav"), s2: s.readFile("rb2.sav") };
    });
  });
}
rollbackScenario("gba/rollback", "gbalink", 900);
rollbackScenario("gba/rollback-game-bioshle", "gba", 500, { biosHle: true });
rollbackScenario("gb/rollback", "gblink", 900);
rollbackScenario("gbc/rollback-game", "gbc", 500);

// Online link: two modules per language talk over an in-memory channel.
function netScenario(name, role, frames, { spec = false, attach = false, mixed = null } = {}) {
  def(name, async (sc) => {
    const load = async (lang) => ({ H: await loadEm(lang), G: await loadEm(lang) });
    // mixed: the comparison is nim<->nim against the given mixed pairing
    const n = await load("nim");
    const r = mixed === "nimH-rustG" ? { H: await loadEm("nim"), G: await loadEm("rust") }
      : mixed === "rustH-nimG" ? { H: await loadEm("rust"), G: await loadEm("nim") } : await load("rust");
    const p = new Pair(sc, n, r);
    sc.roms.add(path.basename(romPath(role)));
    const romb = rom(role);
    p.do("netlink init", (b) => {
      const res = [];
      for (const [k, host] of [["H", 1], ["G", 0]]) {
        const s = b[k];
        s.f("netlink_set_speculative", spec ? 1 : 0);
        s.write("rom.gba", romb);
        if (attach) {
          s.ccall("initFromEmscripten", null, ["string"], ["rom.gba"]);
          for (let i = 0; i < (host ? 40 : 55); i++) s.f("loop_tick");
          res.push(s.f("gba_awaiting_link"), s.f("netlink_attach", host, 0), s.f("netlink_attach", host, 0));
        } else {
          res.push(s.ccall("netlink_init", "number", ["string", "number", "number"], ["rom.gba", host, 0]));
        }
        res.push(s.f("gba_awaiting_link"), s.f("netlink_crc_mismatch"));
        s.buf = s.M._malloc(1 << 16);
        emAudio(s);
      }
      return res;
    });
    const pump = (b, from, to) => {
      const s = b[from], d = b[to];
      const chunks = [];
      for (;;) {
        const k = s.f("netlink_drain", s.buf, 1 << 16);
        if (!k) break;
        const bytes = s.read(s.buf, k);
        chunks.push(bytes);
        // delivered in two pieces: framing must not care
        const cut = k >> 1;
        for (const part of [bytes.subarray(0, cut), bytes.subarray(cut)]) {
          if (!part.length) continue;
          d.heap.set(part, d.buf);
          chunks.push(d.f("netlink_feed", d.buf, part.length));
        }
      }
      return chunks;
    };
    const { w, h } = SYS.gba;
    let presented = 0;
    for (let f = 0; f < N(frames); f++) {
      setClock(f);
      const o = p.do(`net round ${f}`, (b) => {
        const o = {};
        for (const [k, script] of [["H", PAD], ["G", PAD2]]) {
          const s = b[k];
          for (const [key, down] of inputsAt(f, script)) s.f("setInput", GB_IDS[key], down);
          const t = s.f("netlink_tick");
          o[k] = { t, stalled: s.f("netlink_stalled"), done: s.f("netlink_peer_done"), err: s.str(s.f("netlink_error_msg")),
            fb: t === 1 ? s.read(s.f("wasm_native_fb_ptr"), w * h * 2) : null, audio: emAudio(s),
            ew: s.f("wasm_ew16", 0x800) };
          if (f % 50 === 0) o[k].debug = s.str(s.f("netlink_debug"));
          if (k === "H" && o[k].fb && b === p.n) sc.saw(o[k].fb);
          o[k].wire = pump(b, k, k === "H" ? "G" : "H");
        }
        return o;
      });
      if (o.H.t === 1) presented++;
      sc.frames++;
    }
    sc.note(`host presented ${presented} frames`);
    p.do("refused mid-link", (b) => {
      const s = b.H;
      const st = emState(s, true);
      const r = { load: emLoad(s, st), rewind: (s.f("setRewindEnabled", 1), s.f("wasm_rewind_pop")),
        clip: s.f("clip_begin", 30, 0), attach: s.f("netlink_attach", 1, 0) };
      s.f("benchFrames", 5);
      s.f("loop_tick");
      s.f("runahead_tick", 2);
      r.after = emState(s, true);
      r.same = r.after && st && Buffer.compare(r.after, st) === 0;
      return r;
    });
    if (!mixed) {
      p.do("garbage on the wire", (b) => {
        const s = b.G;
        s.heap.set(noise(64, 99), s.buf);
        return { feed: s.f("netlink_feed", s.buf, 64), feed0: s.f("netlink_feed", s.buf, 0), tick: s.f("netlink_tick"), err: s.str(s.f("netlink_error_msg")) };
      });
    }
    p.do("netlink exit", (b) => {
      b.H.f("netlink_exit");
      const bye = pump(b, "H", "G");
      const g = [b.G.f("netlink_tick"), b.G.f("netlink_peer_done"), b.G.f("netlink_stalled")];
      for (let i = 0; i < 30; i++) b.H.f("loop_tick");
      return { bye, g, h: [b.H.f("netlink_tick"), emObs(b.H, "gba"), b.H.f("netlink_drain", b.H.buf, 100)], sav: b.H.readFile("rom.sav") };
    });
  });
}
netScenario("gba/netlink", "gbalink", 3000);
netScenario("gba/netlink-speculative", "gbalink", 900, { spec: true });
netScenario("gba/netlink-attach", "gbalink", 2000, { attach: true });
netScenario("gba/netlink-game", "gba", 500);
netScenario("gba/netlink-mixed nimHost-rustGuest", "gbalink", 2000, { mixed: "nimH-rustG" });
netScenario("gba/netlink-mixed rustHost-nimGuest", "gbalink", 2000, { mixed: "rustH-nimG" });

// ---- DS ----

def("ds/run", async (sc) => {
  const p = await ndsPair(sc);
  p.do("synth firmware, no core", (s) => ({ fw: s.read(s.f("nds_synth_firmware"), 256 * 1024), probe: ndsProbe(s) }));
  ndsBoot(p, "nds");
  ndsRun(p, 0, N(900), { probeEvery: 120 });
});

def("ds/homebrew", async (sc) => {
  const p = await ndsPair(sc);
  for (const role of ["nds2d", "ndstext", "nds3d", "ndssnd", "ndsperiph"]) {
    ndsBoot(p, role, { useLoad: role !== "nds2d" });
    ndsRun(p, 0, N(240), { label: role, probeEvery: 80 });
  }
});

def("ds/state", async (sc) => {
  const p = await ndsPair(sc);
  ndsBoot(p, "nds");
  ndsRun(p, 0, N(700), { probeEvery: 0 });
  const [pn, pr] = p.both((s) => ndsState(s, "packed"));
  const [qn, qr] = p.both((s) => ndsState(s, "plain"));
  p.do("state packed", (s) => ndsPacked(s));
  p.do("state thumb", (s) => ndsPacked(s, "thumb"));
  p.do("state plain", (s) => ndsState(s, "plain"));
  const t0 = N(700);
  ndsRun(p, t0, t0 + 60, { label: "after save", probeEvery: 0 });
  p.do("load own", (s) => ndsLoad(s, s === p.n ? pn : pr));
  ndsRun(p, t0, t0 + 60, { label: "replay own", probeEvery: 0 });
  p.do("load cross packed", (s) => ndsLoad(s, s === p.n ? pr : pn));
  ndsRun(p, t0, t0 + 60, { label: "replay cross", probeEvery: 0 });
  p.do("load cross plain keep", (s) => ndsLoad(s, s === p.n ? qr : qn, 1));
  ndsRun(p, t0, t0 + 120, { label: "replay cross plain", probeEvery: 60 });
  // refusals
  const good = p.do("good", (s) => ndsPacked(s)).raw;
  const plain = p.do("good plain", (s) => ndsState(s, "plain"));
  p.do("null", (s) => [s.f("nds_state_load", 0, 10), s.f("nds_state_error_kind"), s.str(s.f("nds_state_error"))]);
  for (const [name, bytes] of badStates(good, plain)) {
    p.do(`load ${name}`, (s) => ({ ...ndsLoad(s, bytes), after: ndsState(s, "plain") }));
  }
  ndsBoot(p, "ndstext", { useLoad: true });
  ndsRun(p, 0, 30, { label: "other game", probeEvery: 0 });
  p.do("load SoulSilver state into another game", (s) => ({ ...ndsLoad(s, s === p.n ? pn : pr), after: ndsState(s, "plain") }));
  const em = await emPair(sc);
  emBoot(em, "gba");
  emRun(em, "gba", 0, 10);
  const [gn, gr] = em.both((s) => emState(s));
  p.do("load a GBA state", (s) => ndsLoad(s, s === p.n ? gn : gr));
  em.do("load a DS state into GBA", (s) => emLoad(s, s === em.n ? pn : pr));
  ndsRun(p, 30, 60, { label: "after refusals" });
});

def("ds/rewind", async (sc) => {
  const p = await ndsPair(sc);
  p.both((s) => s.f("nds_rewind_enable", 1, 0));
  ndsBoot(p, "nds");
  ndsRun(p, 0, N(600), { probeEvery: 100 });
  const strip = () => p.do("scrub", (s) => {
    const n = s.f("nds_rewind_scrub_generate", 7);
    const w = s.f("nds_rewind_scrub_thumb_w"), h = s.f("nds_rewind_scrub_thumb_h");
    const o = { n, w, h, depth: s.f("nds_rewind_depth"), bytesNonzero: s.f("nds_rewind_bytes") > 0,
      thumbs: s.read(s.f("nds_rewind_scrub_thumbs_ptr"), n * w * h * 2), samples: [] };
    for (let i = -1; i <= n; i++) {
      const sz = s.f("nds_rewind_scrub_state_size", i);
      o.samples.push({ ago: s.f("nds_rewind_scrub_seconds_ago", i), sz: !!sz, img: sz ? packed(s.read(s.f("nds_state_data"), sz)) : null,
        differs: s.f("nds_rewind_scrub_save_differs", i) });
    }
    s.f("nds_rewind_scrub_release");
    o.rel = s.f("nds_rewind_scrub_thumbs_ptr");
    o.obs = ndsObs(s);
    return o;
  });
  strip();
  for (let i = 0; i < 25; i++) p.do(`pop ${i}`, (s) => ({ r: s.f("nds_rewind_pop"), ...ndsObs(s), d: s.f("nds_rewind_depth") }));
  ndsRun(p, N(600), N(700), { label: "after pops" });
  strip();
  p.do("commit 3", (s) => ({ r: s.f("nds_rewind_commit", 3), bad: s.f("nds_rewind_commit", 50), ...ndsObs(s), d: s.f("nds_rewind_depth") }));
  ndsRun(p, N(700), N(800), { label: "after commit" });
  p.do("state load keeps ring", (s) => { const st = ndsState(s, "packed"); return [ndsLoad(s, st, 1), s.f("nds_rewind_depth"), ndsLoad(s, st, 0), s.f("nds_rewind_depth")]; });
  ndsRun(p, N(800), N(900), { label: "after load" });
  p.both((s) => s.f("nds_rewind_enable", 0, 0));
  p.do("off", (s) => [s.f("nds_rewind_pop"), s.f("nds_rewind_depth"), s.f("nds_rewind_scrub_generate", 3)]);
});

def("ds/rewind-cap", async (sc) => {
  const p = await ndsPair(sc);
  p.both((s) => s.f("nds_rewind_enable", 1, 12 << 20));
  ndsBoot(p, "nds");
  ndsRun(p, 0, N(600), { probeEvery: 0 });
  const [a, b] = p.both((s) => [s.f("nds_rewind_depth"), s.f("nds_rewind_bytes")]);
  sc.note(`depth nim ${a[0]} rust ${b[0]}; bytes nim ${a[1]} rust ${b[1]}`);
  if (a[0] !== b[0]) sc.fail("depth under the cap", `nim ${a[0]}, rust ${b[0]}`);
}, "the encoders' packed sizes differ, so a byte cap holds a different amount of history");

def("ds/runahead", async (sc) => {
  const p = await ndsPair(sc);
  ndsBoot(p, "nds");
  ndsRun(p, 0, N(700), { ahead: (f) => (f >> 4) & 3 });
  p.both((s) => s.f("nds_set_hd", 2));
  ndsRun(p, N(700), N(800), { ahead: (f) => 1 + (f & 1), hd: true, label: "hd2 runahead" });
  p.do("runahead off", (s) => [s.f("nds_runahead", 0), s.f("nds_runahead", -1)]);
});

def("ds/hd", async (sc) => {
  const p = await ndsPair(sc);
  for (const role of ["nds3d", "nds"]) {
    ndsBoot(p, role);
    // SoulSilver draws its first 3D near frame 500
    let f = role === "nds" ? N(600) : 0;
    if (f) ndsRun(p, 0, f, { label: "to 3D", probeEvery: 0 });
    for (const k of [1, 2, 3, 4, 0, 9, 1]) {
      p.do(`set_hd ${k}`, (s) => { s.f("nds_set_hd", k); return s.f("nds_hd_scale"); });
      const n = role === "nds" ? N(60) : N(40);
      ndsRun(p, f, f + n, { hd: true, label: `${role} hd ${k}`, probeEvery: 0 });
      f += n;
    }
    p.do("state with hd", (s) => ndsPacked(s, "thumb"));
  }
});

def("ds/gpu-export", async (sc) => {
  const p = await ndsPair(sc);
  for (const [role, hd, skip, back] of [["nds3d", 1, 1, 1], ["nds", 1, 1, 0], ["nds", 2, 1, 0], ["nds", 1, 0, 1]]) {
    p.both((s) => { s.f("nds_set_gpu", 1); s.f("nds_set_gpu_skip", skip); s.f("nds_set_gpu_handback", back); s.f("nds_set_hd", hd); });
    ndsBoot(p, role);
    ndsRun(p, 0, N(role === "nds" ? 800 : 60), { gpu: true, hd: hd > 1, label: `${role} hd${hd} skip${skip} back${back}`, probeEvery: 0 });
    p.do("put screens + state", (s) => {
      const q = s.put(noise(DSFB * 2, 21));
      s.f("nds_put_screens", q, q + DSFB);
      s.f("nds_put_screens", 0, q);
      s.free(q);
      return { obs: ndsObs(s), cur: s.f("nds_gpu_current"), st: ndsPacked(s) };
    });
    p.both((s) => s.f("nds_set_gpu", 0));
    p.do("gpu off", (s) => ndsGpuObs(s));
    p.both((s) => s.f("nds_set_gpu", 1));
    p.do("gpu on again", (s) => [s.f("nds_gpu_current"), s.f("nds_gpu_frames")]);
  }
  p.both((s) => { s.f("nds_set_gpu", 0); s.f("nds_set_gpu_skip", 0); s.f("nds_set_gpu_handback", 0); s.f("nds_set_hd", 1); });
});

def("ds/cheats", async (sc) => {
  const p = await ndsPair(sc);
  const lists = [
    "[x] ar32\n0211F000 12345678\n\n[x] ar16\n1211F004 0000BEEF\n\n[x] ar8\n2211F006 000000AA\n",
    "[x] cond\n5211F000 12345678\n0211F010 00000001\nD2000000 00000000\n\n[ ] off\n0211F020 FFFFFFFF\n",
    "[x] bad hex\nZZZZZZZZ 00000000\n\n[x] odd\n0211F000\n\n[x] loop\nC0000000 00000003\n1211F030 00000001\nD2000000 00000000\n",
    "[x] cb\n0011F040 00000001\n\n[x]\n\n[x] long\n" + "0211F050 00000001\n".repeat(200),
    "",
  ];
  const r = prng(5);
  let fuzz = "";
  for (let i = 0; i < 40; i++) {
    const h = (n) => Array.from({ length: n }, () => "0123456789ABCDEF"[r() & 15]).join("");
    fuzz += `[ ] f${i}\n${h(8)} ${h(8)}\n${h(8)} ${h(r() % 2 ? 8 : 4)}\n\n`;
  }
  lists.splice(4, 0, fuzz);
  for (const role of ["ndscheat", "nds"]) {
    p.do("cheats with no core", (s) => { const q = s.put(new TextEncoder().encode(lists[0])); const e = s.str(s.f("nds_load_cheats", q, lists[0].length)); s.free(q); return e; });
    ndsBoot(p, role);
    let f = 0;
    for (const [i, text] of lists.entries()) {
      p.do(`${role} load cheats ${i}`, (s) => {
        const b = new TextEncoder().encode(text);
        const q = s.put(b);
        const e = s.str(s.f("nds_load_cheats", q, b.length));
        s.free(q);
        return e;
      });
      ndsRun(p, f, f + N(60), { label: `${role} cheats ${i}`, probeEvery: 30 });
      f += N(60);
    }
    p.do("cheats zero length", (s) => s.str(s.f("nds_load_cheats", 0, 0)));
  }
});

def("ds/save+firmware", async (sc) => {
  const p = await ndsPair(sc);
  ndsBoot(p, "ndssave");
  ndsRun(p, 0, N(300), { probeEvery: 30, each: (s, f) => { if (f % 30 === 29) { s.f("nds_save_clean"); s.f("nds_firmware_clean"); } } });
  const save = p.do("export save", (s) => s.read(s.f("nds_save_ptr"), s.f("nds_save_size")));
  p.do("reboot with save", (s) => ({ r: s.f("nds_reboot", s.put(save), save ? save.length : 0), probe: ndsProbe(s) }));
  ndsRun(p, 0, N(200), { label: "rebooted", probeEvery: 50 });
  for (const [name, b] of [["sav 512", noise(512, 1)], ["sav 8K", noise(8192, 2)], ["sav 64K", noise(65536, 3)], ["dsv footer", (() => { const c = new Uint8Array(8192 + 122); c.set(noise(8192, 4)); c.set(new TextEncoder().encode("|<--Snip-->|"), 8192); return c; })()]]) {
    ndsBoot(p, "ndssave", { save: b });
    ndsRun(p, 0, N(120), { label: name, probeEvery: 40 });
  }
  // firmware: the synthesized one edited, and garbage
  const fw = p.do("synth fw", (s) => s.read(s.f("nds_synth_firmware"), 256 * 1024));
  const fw2 = fw.slice(); fw2[0x3ff00] ^= 0x55;
  for (const [name, b] of [["fw edited", fw2], ["fw garbage 256K", noise(256 * 1024, 5)], ["fw short", noise(1000, 6)]]) {
    ndsBoot(p, "nds", { fw: b });
    ndsRun(p, 0, N(150), { label: name, probeEvery: 50 });
  }
  ndsBoot(p, "ndspower");
  ndsRun(p, 0, N(400), { label: "power", probeEvery: 50 });
  p.do("reboot after power off", (s) => ({ r: s.f("nds_reboot", 0, 0), off: s.f("nds_powered_off") }));
  ndsRun(p, 0, 60, { label: "power rebooted" });
});

def("ds/input+mic+lid", async (sc) => {
  const p = await ndsPair(sc);
  for (const role of ["ndsperiph", "nds"]) {
    ndsBoot(p, role);
    ndsRun(p, 0, N(500), { label: role, probeEvery: 100,
      each: (s, f) => {
        const n = 16000 / 60 | 0;
        const pcm = new Int16Array(n);
        for (let i = 0; i < n; i++) pcm[i] = Math.round(Math.sin((f * n + i) * 0.17) * 12000 * (f % 50 < 25 ? 1 : 0.1));
        const q = s.put(new Uint8Array(pcm.buffer));
        s.f("nds_push_mic", q, n, 16000);
        s.f("nds_push_mic", q, 0, 16000);
        s.f("nds_push_mic", 0, n, 16000);
        s.free(q);
        if (f % 100 === 50) s.f("nds_set_lid", 1);
        if (f % 100 === 75) s.f("nds_set_lid", 0);
        s.f("nds_set_button", 10, f % 70 < 5 ? 1 : 0);
        s.f("nds_set_button", 11, f % 90 < 5 ? 1 : 0);
        s.f("nds_set_button", 12, 1);
        s.f("nds_set_button", -1, 1);
        if (f % 97 === 3) s.f("nds_set_touch", 300, -20, 1);
      } });
  }
});

def("ds/slot2", async (sc) => {
  const p = await ndsPair(sc);
  const gba = rom("gbarumble");
  for (const kind of [0, 1, 2, 3, 4, -1]) {
    ndsBoot(p, "ndsslot2");
    p.do(`insert slot2 kind ${kind}`, (s) => {
      const q = kind === 1 ? s.put(gba) : 0;
      const sv = kind === 1 ? s.put(noise(0x8000, 3)) : 0;
      const r = s.f("nds_insert_slot2", kind, q, kind === 1 ? gba.length : 0, sv, kind === 1 ? 0x8000 : 0);
      s.free(q); s.free(sv);
      return r;
    });
    ndsRun(p, 0, N(200), { label: `slot2 ${kind}`, probeEvery: 20,
      each: (s, f) => { if (f % 20 === 0) s.dirty = s.f("nds_slot2_save_dirty"); } });
    p.do("slot2 dirty", (s) => [s.f("nds_slot2_save_dirty"), s.f("nds_rumble")]);
  }
});

def("ds/payload+unload+errors", async (sc) => {
  const p = await ndsPair(sc);
  p.do("no core", (s) => ({ a: [s.f("nds_run_frame"), s.f("nds_frame_count"), s.f("nds_fb555_top"), s.f("nds_hd_fb555_top"),
    s.f("nds_reboot", 0, 0), s.f("nds_payload_take"), s.f("nds_payload_restore"), s.f("nds_payload_restore_checked"),
    s.f("nds_runahead", 2), s.f("nds_rewind_pop"), s.f("nds_rewind_commit", 0), s.f("nds_state_size", 0),
    s.f("nds_insert_slot2", 2, 0, 0, 0, 0), s.f("nds_gpu_current"), s.f("nds_gpu_frames"), s.f("nds_gpu_scene"), s.f("nds_audio_frames"),
    s.f("nds_audio_ptr"), s.f("nds_save_size"), s.f("nds_firmware_len"), s.f("nds_rumble"), s.f("nds_slot2_save_dirty")],
    status: s.str(s.f("nds_status")), fbTop: s.read(s.f("nds_fb_top"), DSW * DSH * 4) }));
  ndsBoot(p, "nds");
  ndsRun(p, 0, N(200), { probeEvery: 0 });
  p.do("payload take/restore", (s) => {
    const n = s.f("nds_payload_take");
    s.f("nds_run_frame"); s.f("nds_run_frame");
    const a = s.f("nds_payload_restore");
    const o1 = ndsObs(s);
    s.f("nds_run_frame");
    const b = s.f("nds_payload_restore_checked");
    return { n, a, b, o1, o2: ndsObs(s), st: ndsState(s, "plain") };
  });
  ndsRun(p, N(200), N(260), { label: "after payload" });
  p.do("reboot keeps ROM", (s) => ({ r: s.f("nds_reboot", 0, 0), probe: ndsProbe(s) }));
  ndsRun(p, 0, N(200), { label: "rebooted" });
  p.do("unload", (s) => { s.f("nds_unload"); return { fb: s.f("nds_fb555_top"), probe: ndsProbe(s), boot: s.f("nds_boot", 0, 0, 0, 0, 0, 0, 0, 0) }; });
  const bad = [["empty rom", new Uint8Array(0)], ["garbage 100", noise(100, 8)], ["garbage 1M", noise(1 << 20, 9)],
    ["header only", () => rom("ndstext").slice(0, 0x200)], ["truncated", () => rom("ndstext").slice(0, rom("ndstext").length >> 1)]];
  for (const [name, b0] of bad) {
    const q = await ndsPair(sc);
    const b = typeof b0 === "function" ? b0() : b0;
    q.do(`${name}: load`, (s) => {
      const rp = s.f("nds_rom_alloc", b.length);
      if (rp) s.heap.set(b, rp);
      return { rp: !!rp, ok: s.f("nds_boot", 0, 0, 0, 0, 0, 0, 0, 0), status: s.str(s.f("nds_status")) };
    });
    ndsRun(q, 0, 30, { label: name, probeEvery: 10, touch: false });
  }
});

// --- Runner ---------------------------------------------------------------------------

if (opt.list) {
  for (const s of scenarios) console.log(s.name);
  for (const [k] of Object.entries(ROLES)) console.log(`rom ${k}: ${romPath(k)}`);
  process.exit(0);
}
if (!opt.nim || !opt.rust) { console.error("need --nim <dir> --rust <dir>"); process.exit(2); }

const results = [];
const t00 = Date.now;
const wall = () => Number(process.hrtime.bigint() / 1000000n);
const start = wall();
for (const { name, fn, known } of scenarios) {
  if (opt.only.length && !opt.only.some((o) => name.includes(o))) continue;
  if (opt.skip.some((o) => name.includes(o))) continue;
  const sc = new Scenario(name);
  const t0 = wall();
  let status = "PASS", detail = "";
  try {
    await fn(sc);
    if (sc.diffs.length) status = "FAIL";
  } catch (e) {
    if (e instanceof Diff) status = "FAIL";
    else if (e instanceof Skip) { status = "SKIP"; detail = e.message; }
    else { status = "ERROR"; detail = e.stack?.split("\n").slice(0, 3).join(" | ") ?? String(e); }
  }
  if (status === "FAIL" && known) { status = "KNOWN"; sc.note(known); }
  const extra = [sc.audioBytes && `${sc.audioBytes} audio bytes`, sc.hdFrames && `${sc.hdFrames} HD frames`,
    sc.gpuScenes && `${sc.gpuScenes} non-empty GPU scenes`].filter(Boolean);
  if (extra.length) sc.note("compared " + extra.join(", "));
  sc.flags.delete("clip history");
  if (sc.flags.size) sc.note("seen: " + [...sc.flags].join(", "));
  if (deflateOnly) { sc.note(`${deflateOnly} packed images equal once inflated, their deflate streams not`); deflateOnly = 0; }
  const secs = ((wall() - t0) / 1000).toFixed(1);
  const line = `${status.padEnd(5)} ${name.padEnd(40)} ${String(sc.frames).padStart(6)} frames ${String(sc.pictures.size).padStart(5)} pictures ${secs.padStart(6)}s  ${[...sc.roms].join(", ")}`;
  console.log(line);
  for (const d of sc.diffs) console.log("      " + d);
  for (const n of sc.notes) console.log("      note: " + n);
  if (detail) console.log("      " + detail);
  results.push({ name, status, frames: sc.frames, diffs: sc.diffs, roms: [...sc.roms] });
  if (global.gc) global.gc();
}
void t00;

const cover = (all, used) => {
  const missing = all.filter((e) => !used.has(e));
  return { n: all.length - missing.length, all: all.length, missing };
};
const ce = cover(EM_EXPORTS, COV.em), cn = cover(NDS_EXPORTS, COV.nds);
console.log(`\ncoverage: em ${ce.n}/${ce.all}, nds ${cn.n}/${cn.all}, total ${ce.n + cn.n}/${ce.all + cn.all} exports exercised`);
if (ce.missing.length) console.log("  em not exercised: " + ce.missing.join(" "));
if (cn.missing.length) console.log("  nds not exercised: " + cn.missing.join(" "));
const by = (s) => results.filter((r) => r.status === s).length;
console.log(`${by("PASS")} pass, ${by("FAIL")} fail, ${by("KNOWN")} known, ${by("ERROR")} error, ${by("SKIP")} skip in ${((wall() - start) / 1000).toFixed(0)} s`);
process.exit(by("FAIL") || by("ERROR") ? 1 : 0);
