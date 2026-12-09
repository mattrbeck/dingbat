// node rust/web/trace.mjs <rom> <frames> [--dmg|--cgb]
// Prints the lockstep tracers' frame lines (hashes only) from the wasm build.
import { readFileSync } from "node:fs";
const [rom, frames = "60", flag] = process.argv.slice(2);
const wasm = new URL("../target/wasm32-unknown-unknown/release/dingbat_web.wasm", import.meta.url);
const { instance } = await WebAssembly.instantiate(readFileSync(wasm), {});
const x = instance.exports;
const bytes = readFileSync(rom);
const at = x.dbw_io(bytes.length); // memory may grow in the call: take the buffer after it
new Uint8Array(x.memory.buffer, at, bytes.length).set(bytes);
x.dbw_freeze_rtc(1_700_000_000);
const nds = /\.nds$/i.test(rom);
const ok = nds ? x.dbw_load_nds(1_700_000_000) : /\.gba$/i.test(rom) ? x.dbw_load_gba(1_700_000_000) : x.dbw_load_gb(flag === "--dmg" ? 1 : flag === "--cgb" ? 2 : 0, 1_700_000_000);
if (!ok) throw new Error("load failed");
const hex = (v) => (v >>> 0).toString(16).toUpperCase().padStart(8, "0");
const t0 = performance.now();
let audio = 0;
for (let f = 0; f < +frames; f++) {
  x.dbw_frame(1_700_000_000);
  audio += x.dbw_audio_len();
  if (nds) console.log(`F ${f} top=${hex(x.dbw_fb_hash())} bot=${hex(x.dbw_fb_hash2())} st=${hex(x.dbw_state_hash())}`);
  else console.log(`F ${f} fb=${hex(x.dbw_fb_hash())} st=${hex(x.dbw_state_hash())}`);
}
console.error(`${frames} frames in ${(performance.now() - t0).toFixed(0)} ms, ${audio / 2} audio frames`);
