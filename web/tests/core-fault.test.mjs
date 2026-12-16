// A bug while a game runs stops that game, not the page, and leaves a trace.
// A trap in the core (a Rust panic aborts into a RuntimeError; an exit()
// throws emscripten's ExitStatus) with a game open stops the game where it
// is - nothing more is run or stored from that core, as after a crash of
// the whole browser - and a card offers the reload that brings a fresh core.
// The trap and the core's last stderr lines go in the log, and over the
// reload into the next page's, whose boot counts the crash as any other.

import test from "node:test";
import assert from "node:assert/strict";
import { loadApp, u8, settle } from "./helpers.mjs";

// A core that records every call into it.
const stubModule = (app) => app.runIn(`
  globalThis.__calls = [];
  const rec = (n, r) => (...a) => { __calls.push(n); return r; };
  globalThis.Module = {
    printErr: coreErr,
    _wasm_state_plain_size: rec("plain_size", 64),
    _wasm_state_size: rec("state_size", 64),
    _wasm_state_data: rec("state_data", 8),
    _wasm_pack_state: rec("pack", 64),
    _wasm_flush_save: rec("flush_save"),
    _setInput: rec("setInput"),
    _loop_tick: rec("loop_tick"),
    _malloc: rec("malloc", 8), _free: rec("free"),
    memory: { buffer: new ArrayBuffer(256) },
  };
`);

const loaded = (app, name = "Kirby.gba", romName = "rom.gba") => {
  app.api.currentOriginalName = name;
  app.api.currentRomName = romName;
};

const logLines = (app) => [...app.runIn("logLines.map((l) => l.text)")];
const cardOpen = (app) => app.document.getElementById("fault-modal").classList.contains("open");
const trap = (app, msg = "unreachable") =>
  app.dispatchWin("error", { error: app.runIn(`new WebAssembly.RuntimeError(${JSON.stringify(msg)})`) });

test("a trap with a game open stops it and shows the card, whose button reloads", async () => {
  const app = await loadApp();
  stubModule(app);
  loaded(app);
  await trap(app);
  assert.ok(cardOpen(app));
  assert.equal(app.document.getElementById("fault-title").textContent, "Kirby stopped");
  assert.equal(app.runIn("paused"), true, "the game is stopped where it is");
  assert.equal(app.runIn("faultStopped"), true);
  assert.equal(app.state.reloads, 0, "the card waits for the player");
  await app.document.getElementById("fault-reload").click();
  assert.equal(app.state.reloads, 1);
});

test("the trap and the core's last stderr lines go in the log", async () => {
  const app = await loadApp();
  stubModule(app);
  loaded(app);
  app.runIn(`Module.printErr("thread '<unnamed>' panicked at gba/src/ppu.rs:812:9:")`);
  app.runIn(`Module.printErr("index out of bounds: the len is 240 but the index is 240")`);
  await trap(app, "Aborted(). Build with -sASSERTIONS for more info.");
  const lines = logLines(app);
  const at = lines.findIndex((l) => /core fault: RuntimeError: Aborted\(\)/.test(l));
  assert.ok(at >= 0, "the trap's message");
  assert.ok(lines.slice(at).some((l) => /stderr: thread '<unnamed>' panicked at gba\/src\/ppu\.rs:812:9:/.test(l)),
            "the panic's place");
  assert.ok(lines.slice(at).some((l) => /stderr: index out of bounds/.test(l)), "and its message");
});

test("the core's stderr keeps only its last lines", async () => {
  const app = await loadApp();
  for (let i = 0; i < 20; i++) app.runIn(`coreErr("line ${i}")`);
  const kept = app.runIn("coreErrLines.slice()");
  assert.equal(kept.length, app.runIn("CORE_ERR_KEEP"));
  assert.equal(kept[kept.length - 1], "line 19");
});

test("a faulted core is not run or stored from again; the crash mark stays", async () => {
  const app = await loadApp();
  stubModule(app);
  loaded(app);
  app.sandbox.FS.files.set("rom.sav", u8(9, 9));
  app.runIn("markPlaying()");
  await settle();
  await trap(app);
  app.runIn("__calls.length = 0");
  const before = new Map(app.idb);
  // Everything a hide, a close and the timers do.
  await app.api.persistSave("rom.gba", "Kirby.gba");
  await app.runIn("persistAutoState()");
  await app.runIn("storeLastFrame({ force: true })");
  app.runIn("clearPlaying(); leaveLastGasp()");
  app.runIn("routeP1Input(4, true); frameAdvance()");
  await settle();
  assert.equal(app.runIn("__calls.join()"), "", "no call into the dead core");
  assert.equal(app.idb.get("save:Kirby.gba"), undefined, "no battery stored");
  assert.equal(app.idb.get("stateauto:Kirby.gba"), undefined, "no session stored");
  assert.equal(Object.keys(app.idb.get("playing") || {}).length, 1, "the next boot counts it");
  assert.equal(app.lsMap.has("dingbat_lastgasp"), false);
  for (const [k, v] of before) if (k !== "playing") assert.equal(app.idb.get(k), v, k);
});

test("the next boot counts the crash and puts the trace in its log", async () => {
  const app = await loadApp();
  stubModule(app);
  loaded(app);
  app.runIn("markPlaying()");
  await settle();
  app.runIn(`coreErr("panicked at core/src/arm.rs:77:5:")`);
  await trap(app);
  const pageId = app.runIn("pageId");
  const saved = app.lsMap.get("dingbat_fault:" + pageId);
  assert.ok(saved, "the trace outlives the page");
  // The reloaded page: the same storage, the old page gone.
  const next = await loadApp({ localStorageSeed: { ["dingbat_fault:" + pageId]: saved } });
  next.idb.set("playing", app.idb.get("playing"));
  await next.runIn("noteCrashedRuns()");
  assert.equal(next.runIn("crashStreak('Kirby.gba')"), 1, "counted as any crash");
  const lines = logLines(next);
  assert.ok(lines.some((l) => /previous run of Kirby\.gba stopped on a core fault/.test(l)));
  assert.ok(lines.some((l) => /core fault: RuntimeError: unreachable/.test(l)));
  assert.ok(lines.some((l) => /stderr: panicked at core\/src\/arm\.rs:77:5:/.test(l)));
  assert.equal(next.lsMap.has("dingbat_fault:" + pageId), false, "logged once");
});

// localStorage as a browser's: its items are its keys (lsKeys).
const storageWith = (app, items) => app.runIn(`(() => {
  const s = Object.create({
    getItem(k) { return Object.hasOwn(this, k) ? this[k] : null; },
    setItem(k, v) { this[k] = String(v); },
    removeItem(k) { delete this[k]; },
  });
  Object.assign(s, ${JSON.stringify(items)});
  globalThis.localStorage = s;
  return s;
})()`);

test("a linked game's trace, which has no mark, is logged; a page still open keeps its own", async () => {
  const app = await loadApp();
  const trace = (game) => JSON.stringify({ game, at: 1, lines: ["core fault: RuntimeError: " + game] });
  const ls = storageWith(app, { "dingbat_fault:gone": trace("Linked.gb"), "dingbat_fault:alive": trace("Open.gba") });
  app.runIn(`navigator.locks = { query: async () => ({ held: [{ name: "dingbat-page:alive" }] }) }`);
  await app.runIn("noteCrashedRuns()");
  const lines = logLines(app);
  assert.ok(lines.some((l) => /previous run of Linked\.gb stopped on a core fault/.test(l)));
  assert.ok(lines.some((l) => /core fault: RuntimeError: Linked\.gb/.test(l)));
  assert.equal(lines.some((l) => /Open\.gba/.test(l)), false);
  assert.equal(ls.getItem("dingbat_fault:gone"), null, "logged once");
  assert.notEqual(ls.getItem("dingbat_fault:alive"), null, "that page's to log");
});

test("a trap with no game open is logged, with no card and nothing kept", async () => {
  const app = await loadApp();
  stubModule(app);
  await trap(app);
  assert.equal(cardOpen(app), false);
  assert.equal(app.runIn("faultStopped"), false, "a game started later still runs and saves");
  assert.ok(logLines(app).some((l) => /core fault: RuntimeError: unreachable/.test(l)));
  assert.equal([...app.lsMap.keys()].some((k) => k.startsWith("dingbat_fault:")), false);
});

test("a trap from a promise counts; an exit counts; other errors do not", async () => {
  const plain = await loadApp();
  loaded(plain);
  await plain.dispatchWin("error", { error: new Error("not the core") });
  await plain.dispatchWin("unhandledrejection", { reason: new TypeError("nor this") });
  assert.equal(cardOpen(plain), false);

  const rejected = await loadApp();
  loaded(rejected);
  await rejected.dispatchWin("unhandledrejection",
    { reason: rejected.runIn(`new WebAssembly.RuntimeError("memory access out of bounds")`) });
  assert.ok(cardOpen(rejected));

  const quit = await loadApp();
  loaded(quit);
  await quit.dispatchWin("error",
    { error: { name: "ExitStatus", message: "Program terminated with exit(1)", status: 1 } });
  assert.ok(cardOpen(quit));
  assert.ok(logLines(quit).some((l) => /core fault: ExitStatus: Program terminated with exit\(1\)/.test(l)));
});

test("what the dead core throws after the first trap adds nothing", async () => {
  const app = await loadApp();
  loaded(app);
  await trap(app);
  const n = logLines(app).length;
  await trap(app, "unreachable again");
  assert.equal(logLines(app).length, n);
});

test("both cores' stderr comes to the page", async () => {
  const app = await loadApp();
  assert.equal(app.runIn("Module.printErr === coreErr"), true, "the GB/GBA core's");
  app.runIn(`globalThis.createNdsCore = async (opts) => { globalThis.__ndsOpts = opts; return {}; }`);
  await app.runIn("loadNdsCore()");
  assert.equal(app.runIn("__ndsOpts.printErr === coreErr"), true, "the DS core's");
});

test("a DS game's trap stops its audio too", async () => {
  const app = await loadApp();
  loaded(app, "Mario.nds", "rom.nds");
  app.runIn(`globalThis.__detached = 0; ndsOut = { reset() {}, detach() { __detached++; } }; ndsQuiet = false`);
  app.runIn(`globalThis.__suspended = 0; window.appAudioOut = () => ({
    ctx: { suspend: async () => { __suspended++; } }, dest: { disconnect() {} } })`);
  await trap(app);
  assert.ok(cardOpen(app));
  assert.equal(app.document.getElementById("fault-title").textContent, "Mario stopped");
  assert.equal(app.runIn("__detached"), 1, "the DS ring");
  assert.equal(app.runIn("__suspended"), 1, "and everything queued");
});

// The core's download failing while a launch waits on it (index.js
// coreFailKind): each failure is named for what would help.
test("a core this browser cannot compile says so; one that will not link offers Update", async () => {
  for (const [e, says] of [
    ['new WebAssembly.CompileError("unknown opcode")', "This browser can't run the emulator. Updating it may fix this."],
    ['new WebAssembly.LinkError("import")', "The emulator's files don't match this version."],
    ['new WebAssembly.CompileError("Refused to compile: unsafe-eval")', "This browser blocked the emulator. Try another browser."],
    ['new TypeError("Failed to fetch")', "Couldn't download the emulator. Check the connection."],
  ]) {
    const app = await loadApp();
    app.runIn("coreWanted = true; runtimeReady = false");
    app.runIn(`coreFailed(${e}, () => {})`);
    assert.ok(app.toasts.some((t) => t.startsWith(says)), e + ": " + JSON.stringify(app.toasts));
    assert.equal(app.state.reloads, 0);
  }
});

// RunPause.bug_fault_wakes_screen: a fault under a flight's hold. The flight's
// end unpauses the dead game; the next return to the tab must not take a
// screen wake lock that nothing lets go of. A live game still takes one.
const wakeGame = async () => {
  const app = await loadApp();
  app.runIn(`
    globalThis.__locks = 0;
    navigator.wakeLock = { request: async () => { __locks++;
      return { release: async () => {}, addEventListener() {} }; } };
    currentRomName = "rom.gba";
    currentOriginalName = "Game.gba";
    document.body.classList.add("has-game", "running");
    paused = false;
    holdForFlight();   // a launch from the home screen: the picture flies in
    0`);
  assert.equal(app.runIn("paused"), true);
  return app;
};

test("a game that faulted during its flight does not keep the screen awake " +
     "(bug_fault_wakes_screen)", async () => {
  const app = await wakeGame();
  app.runIn(`coreFault(new WebAssembly.RuntimeError("unreachable")); 0`);
  assert.equal(app.runIn("faultStopped"), true, "the fault card is up");
  app.runIn("releaseFlight(); 0"); // the flight lands
  await app.dispatchDoc("visibilitychange", {});
  await settle();
  assert.equal(app.runIn("__locks"), 0, "a dead game must not hold the screen awake");
});

test("a game whose flight lands keeps the screen awake", async () => {
  const app = await wakeGame();
  app.runIn("releaseFlight(); 0");
  await app.dispatchDoc("visibilitychange", {});
  await settle();
  assert.equal(app.runIn("__locks"), 1);
});
