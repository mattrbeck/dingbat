// Online link between the iOS app and the web build: the app in a headless
// iOS simulator and the real web build in headless Chromium pair through a
// local signaling server (web/signaling/server.js) and link over a WebRTC
// data channel, as an iPhone and a browser do over the internet. Both play
// scripted buttons (so each mispredicts the other and rolls back), stop at
// the same frame, and must then hold byte-identical states for both
// players' cores: the native core and the wasm core running in lockstep.
// Nothing leaves the machine but a STUN query; both run muted. The app
// writes its hashes to tmp/linkdump.txt in its container.
//
//   rust/tools/build-ios-core.sh sim && ios/build-webrtc.sh sim && (cd ios && xcodegen generate)
//   xcodebuild ... -sdk iphonesimulator -derivedDataPath <dd> build   # Debug
//   rust/web-em/build.sh                       # web/em.wasm
//   node ios/e2e/link.mjs <path to Dingbat.app> [simulator udid]
//
// Cases: the same GBA game on both sides (no transfer); the same GB game;
// two different GBA games (each side sends the other its ROM first), and
// the same with the friend's game already in one side's library (it says
// so, and that ROM never crosses); and the manual code exchange with no
// server at all (each side pastes the other's code; the app's goes through
// tmp/linkcode.txt and tmp/friendcode.txt). Each case also runs the sync
// checks (docs/dev/multiplayer.md): the page compares the app's fingerprints
// with its own, and the native and wasm ones must agree at every one. One
// case sets the page's copy of the app's game back: both must re-sync and
// end identical.
//
// Each player's state waits for its own yes to a different game. In "two
// GBA games, the app's yes after 4 s" the page logs every channel message
// by kind, and the app's state must come no sooner than its yes; in "two
// GBA games, both asked, the app says no" neither side says yes, the app
// declines after 4 s, and no state or ROM crosses either way. The app's
// question is pictured in link-*-question.png.

import { spawn, execFileSync } from "node:child_process";
import { readFileSync, writeFileSync, copyFileSync, mkdirSync, existsSync, rmSync, openSync, closeSync } from "node:fs";
import { join } from "node:path";
import { createRequire } from "node:module";
import assert from "node:assert/strict";
import { serveWeb, builtWeb, WEB, sleep, agreeToDifferentGame } from "../../web/e2e/devices.mjs";

const APP = process.argv[2];
const UDID = process.argv[3] || process.env.SIMDEV || "20B3E400-B140-4C0D-A981-A87BDBEDAEF9";
const BUNDLE = "com.mattrb.dingbat";
// Muted through the launch arguments, which the app's defaults always read
// (a `defaults write` from outside can land beside its container).
const MUTED = ["-audio.muted", "YES"];
const ROOT = new URL("../..", import.meta.url).pathname;
const SHOTS = process.env.SHOTS || "/tmp";
if (!APP) { console.error("usage: node ios/e2e/link.mjs <Dingbat.app> [udid]"); process.exit(2); }
if (!builtWeb()) { console.error("web/em.wasm not built"); process.exit(2); }
const playwright = createRequire(join(WEB, "package.json"))("playwright");

const simctl = (...a) => execFileSync("xcrun", ["simctl", ...a], { encoding: "utf8" });
const trySimctl = (...a) => { try { return simctl(...a); } catch { return ""; } };

const fnv = (bytes) => {
  let h = 0x811c9dc5 >>> 0;
  for (const b of bytes) h = Math.imul(h ^ b, 0x01000193) >>> 0;
  return h.toString(16);
};

const PORT = 18790 + Math.floor(Math.random() * 1000);
const signal = spawn(process.execPath, [join(WEB, "signaling/server.js"), String(PORT)],
                     { stdio: ["ignore", "ignore", "inherit"] });
await sleep(500);

const web = await serveWeb();
const browser = await playwright.chromium.launch({ headless: true, args: ["--mute-audio"] });

// The app's NSLog lines go to the simulator's system log (a newer runtime
// no longer copies them to the --stderr file): streamed into `log` from
// launch until stopAppLog().
let appLogProc = null, appLogFd = null;
const stopAppLog = async () => {
  if (!appLogProc) return;
  await sleep(500);
  appLogProc.kill();
  await new Promise((r) => appLogProc.exitCode !== null ? r() : appLogProc.once("exit", r));
  closeSync(appLogFd);
  appLogProc = null;
};

// The app, freshly installed and muted, with `rom` in its library.
const launchApp = (rom, args, log, extra = []) => {
  trySimctl("boot", UDID);
  simctl("bootstatus", UDID);
  trySimctl("terminate", UDID, BUNDLE);
  trySimctl("uninstall", UDID, BUNDLE);
  simctl("install", UDID, APP);
  const data = simctl("get_app_container", UDID, BUNDLE, "data").trim();
  mkdirSync(join(data, "Documents/roms"), { recursive: true });
  for (const r of [...extra, rom]) copyFileSync(r, join(data, "Documents/roms", r.split("/").pop()));
  simctl("spawn", UDID, "defaults", "write", BUNDLE, "audio.muted", "-bool", "true");
  if (existsSync(log)) rmSync(log);
  if (existsSync(log + ".out")) rmSync(log + ".out");
  if (appLogProc) { appLogProc.kill(); closeSync(appLogFd); }
  appLogFd = openSync(log, "w");
  appLogProc = spawn("xcrun", ["simctl", "spawn", UDID, "log", "stream", "--style", "compact",
                               "--predicate", 'process == "Dingbat"'], { stdio: ["ignore", appLogFd, appLogFd] });
  execFileSync("sleep", ["1"]);
  simctl("launch", "--stdout=" + log + ".out", UDID, BUNDLE, ...MUTED, ...args);
};

const STOP = 600;

// Every rollback message on a data channel, by its kind byte and when:
// window.__rx (received) and window.__tx (sent).
const logChannels = () => {
  const at = () => performance.now();
  const kind = (b) => b instanceof ArrayBuffer ? (b.byteLength ? new Uint8Array(b)[0] : -1)
    : ArrayBuffer.isView(b) ? (b.byteLength ? new Uint8Array(b.buffer, b.byteOffset, 1)[0] : -1) : null;
  window.__rx = []; window.__tx = [];
  const P = RTCDataChannel.prototype;
  const on = Object.getOwnPropertyDescriptor(P, "onmessage");
  Object.defineProperty(P, "onmessage", { configurable: true, get() { return on.get.call(this); },
    set(f) { on.set.call(this, f && ((e) => { const k = kind(e.data); if (k !== null) window.__rx.push([k, at()]); return f.call(this, e); })); } });
  const send = P.send;
  P.send = function (d) { const k = kind(d); if (k !== null) window.__tx.push([k, at()]); return send.call(this, d); };
};
const STATE_BEGIN = 2, ROM_BEGIN = 4, HELLO = 0;
const kindsOf = (page, which) => page.evaluate((w) => window[w].map((e) => e[0]), which);

const runCase = async (name, { webRom, appRom, appGame, manual = false, webHas = [], appHas = [], expect, drift = 0,
                               yesAfter = 0 }) => {
  console.log(`\n${name}`);
  const code = "T" + Math.random().toString(36).slice(2, 8).toUpperCase();
  const log = join(SHOTS, `link-${name.replace(/\W+/g, "-")}.log`);
  const ctx = await browser.newContext({ serviceWorkers: "block", viewport: { width: 1000, height: 800 } });
  await ctx.addInitScript(logChannels);
  const page = await ctx.newPage();
  page.on("console", (m) => { if (/netplay/.test(m.text())) console.log("  web:", m.text()); });
  // The manual case points both at a server that is not there.
  const sig = "ws://127.0.0.1:" + (manual ? 9 : PORT);
  await page.goto(web.url + "?signal=" + sig);
  await page.waitForFunction(() => typeof Module !== "undefined" && !!Module._rollback_tick, null, { timeout: 30000 });
  await agreeToDifferentGame(page);
  // Games already in the browser's library: each added, then Menu > Library.
  for (const r of webHas) {
    const [c] = await Promise.all([page.waitForEvent("filechooser"),
      page.locator("#home-load, #lib-add, #home-solo-add").locator("visible=true").first().click()]);
    await c.setFiles({ name: r.split("/").pop(), mimeType: "application/octet-stream", buffer: readFileSync(r) });
    await page.waitForFunction(() => document.body.classList.contains("running") && !paused, null, { timeout: 20000 });
    await page.evaluate(() => document.getElementById("main-menu").click());
    await page.waitForFunction(() => !document.body.classList.contains("running"), null, { timeout: 10000 });
  }
  const [chooser2] = await Promise.all([
    page.waitForEvent("filechooser"),
    page.locator("#home-load, #lib-add, #home-solo-add").locator("visible=true").first().click(),
  ]);
  await chooser2.setFiles({ name: webRom.split("/").pop(), mimeType: "application/octet-stream",
                           buffer: readFileSync(webRom) });
  await page.waitForFunction(() => document.body.classList.contains("running") && !paused, null, { timeout: 20000 });
  // Scripted buttons by frame, and a stop at STOP: set inside the tick so
  // what is simulated is what netplay.js sends.
  await page.evaluate(([stop, drift]) => {
    const tick = Module._rollback_tick;
    Module._rollback_tick = () => {
      const h = Module._rollback_head();
      // The page's copy of the app's game, saved at drift - 150 and loaded
      // back at drift with every input in: no input explains it.
      if (drift && !window.__drifted && net?.rb) {
        const remote = 1 - net.rb.localPlayer;
        if (!window.__old && h >= drift - 150) {
          const n = Module._rollback_dump_size(remote);
          window.__old = new Uint8Array(Module.memory.buffer, Module._rollback_dump_data(), n).slice();
        }
        if (window.__old && h >= drift) {
          if (Module._rollback_confirmed() !== h - 1) return -1;
          window.__drifted = true;
          const p = Module._malloc(window.__old.length);
          new Uint8Array(Module.memory.buffer, p, window.__old.length).set(window.__old);
          Module._rollback_load_state(remote, p, window.__old.length);
          Module._free(p);
        }
      }
      if (h >= stop) return -1;
      localButtons = ((h / 29) | 0) % 2 ? 1 << 4 : ((h / 41) | 0) % 2 ? 1 << 7 : 0;
      return tick(localButtons);
    };
  }, [STOP, drift]);

  launchApp(appRom, ["-autoplay", appGame, "-signal", sig,
                     ...(manual ? ["-link-manual"] : ["-link", code]),
                     "-link-stop-at", String(STOP), "-link-press", "-link-accept-mismatch",
                     "-link-mismatch-after", String(yesAfter)], log, appHas);
  await sleep(1500);
  await page.click("#menu-btn");
  await page.click("#net-connect");
  if (manual) {
    // The page's own probe found no server: it may already be there.
    await sleep(300);
    if (await page.isVisible("#net-to-manual")) await page.click("#net-to-manual");
    const webCode = await page.waitForFunction(() => net?.manualCode, null, { timeout: 20000 })
      .then((h) => h.jsonValue());
    const tmp = join(simctl("get_app_container", UDID, BUNDLE, "data").trim(), "tmp");
    let appCode = "";
    for (let i = 0; i < 100 && !appCode; i++) {
      await sleep(200);
      if (existsSync(join(tmp, "linkcode.txt"))) appCode = readFileSync(join(tmp, "linkcode.txt"), "utf8").trim();
    }
    assert.ok(appCode, "the app minted a code");
    console.log(`  codes: app ${appCode.length} chars, web ${webCode.length} chars`);
    writeFileSync(join(tmp, "friendcode.txt"), webCode);
    await page.fill("#net-manual-in", appCode);
    await page.click("#net-manual-confirm");
  } else {
    await page.fill("#net-code-input", code);
    await page.click("#net-join-go");
  }

  if (yesAfter) {
    // The app's HELLO is in; its question is up for yesAfter seconds.
    await page.waitForFunction(() => window.__rx.some((e) => e[0] === 0), null, { timeout: 30000 });
    await sleep(1500);
    trySimctl("io", UDID, "screenshot", join(SHOTS, `link-${name.replace(/\W+/g, "-")}-question.png`));
  }
  // Linked on both sides, then both at the stop with every input in.
  await page.waitForFunction(() => rollbackMode, null, { timeout: 60000 });
  console.log("  web linked");
  // The app's state: after its HELLO always, and after its yes when asked.
  const rx = await page.evaluate(() => window.__rx);
  const helloAt = rx.find((e) => e[0] === 0)?.[1], stateAt = rx.find((e) => e[0] === 2)?.[1];
  assert.ok(helloAt !== undefined && stateAt !== undefined && stateAt > helloAt, "the app's state came after its HELLO");
  console.log(`  the app's state came ${Math.round(stateAt - helloAt)} ms after its HELLO`);
  if (yesAfter) assert.ok(stateAt - helloAt >= yesAfter * 1000 - 300, "the app's state waited for its yes");
  // A re-sync restarts the frame count: the stop is reached in the new session.
  await page.waitForFunction(([stop, drift]) => Module._rollback_head() >= stop &&
    Module._rollback_confirmed() === stop - 1 && (!drift || net.rb.resyncs >= 1),
    [STOP, drift], { timeout: 90000 });
  let appLine = "", appState = "";
  for (let i = 0; i < 100 && !appLine; i++) {
    await sleep(200);
    const f = join(simctl("get_app_container", UDID, BUNDLE, "data").trim(), "tmp/linkdump.txt");
    appState = existsSync(f) ? readFileSync(f, "utf8").trim() : "";
    appLine = appState.startsWith("LINKDUMP") ? appState : "";
  }
  trySimctl("io", UDID, "screenshot", join(SHOTS, `link-${name.replace(/\W+/g, "-")}.png`));
  const xfer = await page.evaluate(() => ({ fromLibrary: net.rb.romFromLibrary, friendHas: net.rb.friendHasRom,
                                            got: net.rb.romGot }));
  const webDump = await page.evaluate(() => {
    const out = { head: Module._rollback_head(), confirmed: Module._rollback_confirmed(), p: [] };
    for (let p = 0; p < 2; p++) {
      const n = Module._rollback_dump_size(p);
      out.p.push(Array.from(new Uint8Array(Module.memory.buffer, Module._rollback_dump_data(), n)));
    }
    return out;
  });
  // The last fingerprint (frame STOP) crosses just after both stop.
  const syncOf = () => page.evaluate(() => ({ checks: net.rb.syncChecks, mismatches: net.rb.syncMismatches,
                                              resyncs: net.rb.resyncs, peerSync: net.rb.peerSync }));
  for (let i = 0; i < 100 && (await syncOf()).checks < STOP / 120; i++) await sleep(100);
  const sync = await syncOf();
  console.log("  sync: web " + JSON.stringify(sync));
  const webLine = `LINKDUMP head=${webDump.head} confirmed=${webDump.confirmed} ` +
    webDump.p.map((b, i) => `p${i}=${b.length}:${fnv(b)}`).join(" ");
  console.log("  app " + (appLine || "(no dump: " + appState + ")"));
  console.log("  web " + webLine);
  // The web peer's own end: Disconnect, two taps; the app keeps its game.
  await page.click("#rb-disconnect");
  await page.click("#rb-disconnect");
  await sleep(1500);
  const after = join(SHOTS, `link-${name.replace(/\W+/g, "-")}-after.png`);
  trySimctl("io", UDID, "screenshot", after);
  const alive = trySimctl("spawn", UDID, "launchctl", "list").includes(BUNDLE);
  await stopAppLog();
  const appLog = readFileSync(log, "utf8");
  const appOut = existsSync(log + ".out") ? readFileSync(log + ".out", "utf8") : "";
  trySimctl("terminate", UDID, BUNDLE);
  await ctx.close();
  assert.ok(appLine, "the app reached the stop frame with every input in");
  assert.equal(appLine, webLine, "both players' cores identical on both sides");
  assert.equal(sync.peerSync, true, "the app's HELLO says it checks");
  if (drift) {
    assert.equal(sync.mismatches, 1, "the set-back copy caught once");
    assert.equal(sync.resyncs, 1, "re-synced once, with the app");
    // The page finishes only on the app's READY: the app restarted too.
    assert.ok(sync.checks >= STOP / 120, "checks carried on after, and agreed");
  } else {
    assert.equal(sync.checks, STOP / 120, "the page compared every fingerprint with the app's");
    assert.equal(sync.mismatches, 0, "native iOS and wasm fingerprints agree");
    assert.equal(sync.resyncs, 0);
  }
  if (expect) {
    const x = xfer;
    console.log("  web transfer " + JSON.stringify(x));
    assert.deepEqual({ fromLibrary: x.fromLibrary, friendHas: x.friendHas }, expect, "who already had which game");
    if (x.fromLibrary) assert.equal(x.got, 0, "the browser was sent nothing it had");
  }
  assert.ok(alive, "the app plays on after the browser disconnects (" + after + ")");
  // Per line: the simulator logs its own "failed"s (IOSurface...).
  assert.ok(!appLog.split("\n").some((l) => /netlink: /.test(l) && /failed|lost/i.test(l)), "no link failure logged");
  console.log("  ok");
};

// A GB stand-in whose state moves every frame and that uses no cable.
const { synctestRom } = await import("../../web/e2e/synctest-rom.mjs");
const SYNCTEST = join(SHOTS, "synctest.gb");
writeFileSync(SYNCTEST, Buffer.from(synctestRom()));

let failed = 0;
const cases = [
  ["same GBA game", { webRom: join(ROOT, "tests/roms/linktest.gba"), appRom: join(ROOT, "tests/roms/linktest.gba"),
                      appGame: "linktest.gba" }],
  ["same GB game", { webRom: join(ROOT, "tests/roms/gblinktest.gb"), appRom: join(ROOT, "tests/roms/gblinktest.gb"),
                     appGame: "gblinktest.gb" }],
  ["two GBA games, sent both ways", { webRom: join(ROOT, "tests/roms/linktest.gba"),
                                      appRom: join(ROOT, "tests/roms/gbaedge.gba"), appGame: "gbaedge.gba" }],
  ["two GBA games, the app already has the browser's", { webRom: join(ROOT, "tests/roms/linktest.gba"),
                                      appRom: join(ROOT, "tests/roms/gbaedge.gba"), appGame: "gbaedge.gba",
                                      appHas: [join(ROOT, "tests/roms/linktest.gba")],
                                      expect: { fromLibrary: false, friendHas: true } }],
  ["two GBA games, the browser already has the app's", { webRom: join(ROOT, "tests/roms/linktest.gba"),
                                      appRom: join(ROOT, "tests/roms/gbaedge.gba"), appGame: "gbaedge.gba",
                                      webHas: [join(ROOT, "tests/roms/gbaedge.gba")],
                                      expect: { fromLibrary: true, friendHas: false } }],
  ["a copy set back on the browser: both re-sync", { webRom: SYNCTEST, appRom: SYNCTEST,
                                                    appGame: "synctest.gb", drift: 300 }],
  ["manual codes, no server", { webRom: join(ROOT, "tests/roms/linktest.gba"), appRom: join(ROOT, "tests/roms/linktest.gba"),
                                appGame: "linktest.gba", manual: true }],
];
cases.push(["two GBA games, the app's yes after 4 s", { webRom: join(ROOT, "tests/roms/linktest.gba"),
  appRom: join(ROOT, "tests/roms/gbaedge.gba"), appGame: "gbaedge.gba", yesAfter: 4 }]);

// Neither says yes; the app says no after 4 s. Nothing of either game crosses.
const runDecline = async (name) => {
  console.log(`\n${name}`);
  const code = "T" + Math.random().toString(36).slice(2, 8).toUpperCase();
  const slug = name.replace(/\W+/g, "-");
  const log = join(SHOTS, `link-${slug}.log`);
  const ctx = await browser.newContext({ serviceWorkers: "block", viewport: { width: 1000, height: 800 } });
  await ctx.addInitScript(logChannels);
  const page = await ctx.newPage();
  const sig = "ws://127.0.0.1:" + PORT;
  await page.goto(web.url + "?signal=" + sig);
  await page.waitForFunction(() => typeof Module !== "undefined" && !!Module._rollback_tick, null, { timeout: 30000 });
  const [chooser] = await Promise.all([page.waitForEvent("filechooser"),
    page.locator("#home-load, #lib-add, #home-solo-add").locator("visible=true").first().click()]);
  await chooser.setFiles({ name: "linktest.gba", mimeType: "application/octet-stream",
                          buffer: readFileSync(join(ROOT, "tests/roms/linktest.gba")) });
  await page.waitForFunction(() => document.body.classList.contains("running") && !paused, null, { timeout: 20000 });
  launchApp(join(ROOT, "tests/roms/gbaedge.gba"), ["-autoplay", "gbaedge.gba", "-signal", sig, "-link", code,
            "-link-decline-mismatch", "-link-mismatch-after", "4"], log);
  await sleep(1500);
  await page.click("#menu-btn");
  await page.click("#net-connect");
  await page.fill("#net-code-input", code);
  await page.click("#net-join-go");
  // Both HELLOs crossed; both questions are up.
  await page.waitForFunction(() => window.__rx.some((e) => e[0] === 0) && window.__tx.some((e) => e[0] === 0),
                             null, { timeout: 30000 });
  await page.waitForFunction(() => !document.getElementById("net-mismatch").hidden, null, { timeout: 10000 });
  await sleep(1500);
  trySimctl("io", UDID, "screenshot", join(SHOTS, `link-${slug}-question.png`));
  console.log("  both asked; the browser's question is up");
  // The app's no ends the session for both.
  const ended = await page.waitForFunction(() => !net || net.ending || !net.rb, null, { timeout: 20000 })
    .then(() => true, () => false);
  await sleep(1000);
  const rx = await kindsOf(page, "__rx"), tx = await kindsOf(page, "__tx");
  const shown = await page.evaluate(() => document.getElementById("net-mismatch").hidden ? "" : "the question");
  trySimctl("io", UDID, "screenshot", join(SHOTS, `link-${slug}-after.png`));
  await stopAppLog();
  const appLog = readFileSync(log, "utf8");
  trySimctl("terminate", UDID, BUNDLE);
  await ctx.close();
  console.log(`  received kinds ${JSON.stringify([...new Set(rx)])}, sent ${JSON.stringify([...new Set(tx)])}` +
              (shown ? `, browser still shows ${shown}` : ""));
  assert.ok(ended, "the app's no ended the browser's session");
  assert.match(appLog, /Dingbat/, "the app's log was read");
  assert.ok(!rx.includes(STATE_BEGIN) && !rx.includes(ROM_BEGIN), "nothing of the app's game came");
  assert.ok(!tx.includes(STATE_BEGIN) && !tx.includes(ROM_BEGIN), "nothing of the browser's game went");
  console.log("  ok");
};

const only = process.env.ONLY;
for (const [name, c] of cases) {
  if (only && !name.includes(only)) continue;
  try { await runCase(name, c); } catch (e) { failed++; console.log("  FAIL " + e.message); }
}
const DECLINE = "two GBA games, both asked, the app says no";
if (!only || DECLINE.includes(only)) {
  try { await runDecline(DECLINE); } catch (e) { failed++; console.log("  FAIL " + e.message); }
}
await browser.close();
web.close();
signal.kill();
trySimctl("terminate", UDID, BUNDLE);
trySimctl("shutdown", UDID);
console.log(failed ? `\n${failed} case(s) failed` : "\nall passed");
process.exit(failed ? 1 : 0);
