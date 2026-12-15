// Every wasm function the front-end calls must be in EXPORTED_FUNCTIONS: a
// missing export fails silently behind the `!Module._name` guards (the clip
// picker shipped that way). EXPORT_ALL does not save it: at -O3 the names
// are minified and em.js only wires `Module["_name"]` for the listed ones.
import { test } from "node:test";
import assert from "node:assert/strict";
import { readFileSync, existsSync } from "node:fs";
import { fileURLToPath } from "node:url";

const read = (f) => readFileSync(new URL(f, import.meta.url), "utf8");

// rust/web-em/build.sh links em.js with this list as EXPORTED_FUNCTIONS.
const exported = () => new Set(read("../../rust/web-em/em.exports").split(/\s+/).filter(Boolean));

// Module.ccall / cwrap take bare names, but nothing uses them for clip or
// rewind, so an identifier scan is the whole surface.
const used = (file) => {
  const src = read("../" + file);
  const names = new Map();   // name -> first line it appears on
  const note = (name, index) => {
    if (!names.has(name)) names.set(name, src.slice(0, index).split("\n").length);
  };
  for (const m of src.matchAll(/Module\.(_[A-Za-z0-9_]+)/g)) note(m[1], m.index);
  for (const m of src.matchAll(/Module\["(_[A-Za-z0-9_]+)"\]/g)) note(m[1], m.index);
  return names;
};

const FRONTEND = ["index.js", "embed.js", "netplay.js", "glpresent.js", "sw.js"];

test("every Module._* the front-end calls is in EXPORTED_FUNCTIONS", () => {
  const exp = exported();
  const missing = [];
  for (const file of FRONTEND) {
    if (!existsSync(fileURLToPath(new URL("../" + file, import.meta.url)))) continue;
    for (const [name, line] of used(file)) {
      if (!exp.has(name)) missing.push(`${file}:${line} ${name}`);
    }
  }
  assert.deepEqual(missing, [],
    "these are called but never exported, so they are undefined at runtime:\n  " +
    missing.join("\n  "));
});

// Named outright: catches an export dropped from the list while the calls stay.
const CLIP_API = [
  "_clip_history_frames", "_clip_scrub_generate", "_clip_scrub_count",
  "_clip_scrub_thumb_w", "_clip_scrub_thumb_h", "_clip_scrub_thumbs_ptr",
  "_clip_scrub_frames_ago", "_clip_begin", "_clip_tick", "_clip_abort",
  "_setClipCapBytes",
];

test("the clip API is exported in full", () => {
  const exp = exported();
  assert.deepEqual(CLIP_API.filter((n) => !exp.has(n)), []);
});

// Against the built em.js when present (gitignored; no-op on a fresh
// checkout), the only place the minified-names failure is visible.
test("the built em.js wires the clip API onto Module", (t) => {
  const emPath = fileURLToPath(new URL("../em.js", import.meta.url));
  if (!existsSync(emPath)) {
    t.skip("web/em.js not built here (run rust/web-em/build.sh)");
    return;
  }
  const em = readFileSync(emPath, "utf8");
  const missing = CLIP_API.filter((n) => !em.includes(`Module["${n}"]`));
  assert.deepEqual(missing, [],
    "built but not reachable from JS — rebuild after editing EXPORTED_FUNCTIONS");
});

// The DS core's memory grows past 2 GB: every export that returns a pointer
// is one index.js hands back unsigned (NDS_POINTER_EXPORTS).
test("every DS export that returns a pointer is read unsigned", () => {
  const lib = read("../../rust/crates/dingbat-em-nds/src/lib.rs");
  const ptrs = [...lib.matchAll(/extern\s+"C"\s+fn\s+(nds_\w+)\s*\([^)]*\)\s*->\s*\*(?:mut|const)\s/g)].map((m) => "_" + m[1]);
  assert.ok(ptrs.length > 10, "no pointer-returning exports found in dingbat-em-nds");
  const list = read("../index.js").match(/const NDS_POINTER_EXPORTS = \[([^\]]+)\]/);
  assert.ok(list, "NDS_POINTER_EXPORTS not found in index.js");
  const listed = new Set([...list[1].matchAll(/"(_\w+)"/g)].map((m) => m[1]));
  assert.deepEqual(ptrs.filter((n) => !listed.has(n)), []);
  assert.ok(listed.has("_malloc"));
});

// The same for the DS core (nds/nds.js, rust/web-em/nds.exports): every
// _nds_* the page names is exported.
test("every DS export the page calls is in the DS core's EXPORTED_FUNCTIONS", () => {
  const exp = new Set(read("../../rust/web-em/nds.exports").split(/\s+/).filter(Boolean));
  const missing = [];
  for (const file of ["index.js", "nds/ndsutil.js", "nds/ndsaudio.js"]) {
    for (const m of read("../" + file).matchAll(/\b(_nds_[a-z0-9_]+)\b/g)) {
      if (!exp.has(m[1])) missing.push(`${file} ${m[1]}`);
    }
  }
  assert.deepEqual([...new Set(missing)], []);
});
