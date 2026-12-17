// An audio interruption's pause given back, on the iOS app in a headless
// simulator: the interruption is the one AVAudioSession posts, through the
// app's `-debug-events` hook (DebugEvents.swift); the web's fixes of
// 2026-12-16 (tools/formal/FINDINGS.md, "Fixed (2026-12-16)"). Muted.
//
//   node ios/e2e/pause-hold.mjs <Dingbat.app (Debug)> [simulator udid]
//
// Cases: the interruption ends under a sheet opened during it: the game
// stays paused until the sheet closes. An interruption during a clip export:
// the export runs on, and the game stays paused until the interruption ends.

import { execFileSync } from "node:child_process";
import { readFileSync, mkdirSync, copyFileSync, existsSync, rmSync } from "node:fs";
import { join } from "node:path";
import assert from "node:assert/strict";
import { streamAppLog } from "./applog.mjs";

const APP = process.argv[2];
const UDID = process.argv[3] || process.env.SIMDEV || "20B3E400-B140-4C0D-A981-A87BDBEDAEF9";
const BUNDLE = "com.mattrb.dingbat";
const GAME = "gblinktest.gb";
if (!APP) { console.error("usage: node ios/e2e/pause-hold.mjs <Dingbat.app> [udid]"); process.exit(2); }

const sleep = (ms) => new Promise((r) => setTimeout(r, ms));
const simctl = (...a) => execFileSync("xcrun", ["simctl", ...a], { encoding: "utf8" });
const trySimctl = (...a) => { try { return simctl(...a); } catch { return ""; } };
const post = (name) => simctl("spawn", UDID, "notifyutil", "-p", "com.mattrb.dingbat.debug." + name);
// DebugEvents' state: bit 0 paused, bit 2 a game.
const state = () => Number(simctl("spawn", UDID, "notifyutil", "-g", "com.mattrb.dingbat.debug.state").trim().split(/\s+/).pop());
const paused = () => (state() & 1) === 1;
let LOG = "", appLogStream = null;
const appLog = () => (LOG && existsSync(LOG) ? readFileSync(LOG, "utf8") : "");
const until = async (what, fn, ms = 20000) => {
  for (const end = Date.now() + ms; ;) {
    const v = fn();
    if (v) return v;
    if (Date.now() > end) throw new Error("timed out waiting for " + what);
    await sleep(300);
  }
};

let failed = false;
const check = (what, ok) => {
  console.log((ok ? "ok   " : "FAIL ") + what);
  if (!ok) failed = true;
};
try {
  trySimctl("boot", UDID);
  simctl("bootstatus", UDID);
  trySimctl("terminate", UDID, BUNDLE);
  trySimctl("uninstall", UDID, BUNDLE);
  simctl("install", UDID, APP);
  const data = simctl("get_app_container", UDID, BUNDLE, "data").trim();
  mkdirSync(join(data, "Documents/roms"), { recursive: true });
  copyFileSync(new URL("../../tests/roms/" + GAME, import.meta.url).pathname, join(data, "Documents/roms", GAME));
  // The app's log in its own tmp/ (ClipExporter.debug's lines; applog.mjs).
  LOG = join(data, "tmp/e2e-app.log");
  appLogStream = streamAppLog(UDID, LOG);
  simctl("launch", UDID, BUNDLE, "-audio.muted", "YES", "-debug-events", "-autoplay", GAME);
  await until("the game running", () => (state() & 5) === 4, 30000);
  await sleep(3000);

  // 1. Paused by the interruption; a sheet opens; the interruption ends.
  post("audio-began");
  await until("the interruption's pause", paused);
  post("sheet-clip");
  await sleep(1500);
  post("audio-resume");
  await sleep(1500);
  check("the game stays paused under the sheet", paused());
  post("sheet-close");
  await sleep(2000);
  check("and plays on once the sheet closes", !paused());

  // 2. An interruption during a clip export (10 s of play behind it).
  await sleep(12000);
  post("clip-export");
  post("audio-began");
  await until("the interruption's pause", paused);
  const early = appLog().includes("clip: replayed");
  if (early) console.log("note: the export finished before the interruption; case 2 proves nothing");
  await until("the export's end", () => appLog().includes("clip: replayed"), 60000);
  await sleep(1500);
  check("the export ran on to its end", appLog().includes("clip: delivered") || appLog().includes("clip: replayed"));
  check("the game stays paused while the interruption lasts", !early && paused());
  post("audio-resume");
  await sleep(1500);
  check("and plays on once it ends", !paused());
} catch (e) {
  failed = true;
  console.error("FAIL " + e.message);
} finally {
  trySimctl("terminate", UDID, BUNDLE);
  trySimctl("shutdown", UDID);
}
process.exit(failed ? 1 : 0);
