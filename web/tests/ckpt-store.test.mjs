// storeCheckpoint re-checks that its moment is still current after storing
// the battery it carries (tools/formal/WebState/SavePersistence.lean,
// bug_ckpt_store_*).
//
// Checkpoints: the session taken every minute of play, so a browser that
// crashes with the game on screen resumes about where it stopped, and the
// earlier moments kept for when the newest one is what crashes.

import test from "node:test";
import assert from "node:assert/strict";
import { loadApp, u8, eq, settle } from "./helpers.mjs";

const MIN = 60 * 1000;

// A core whose state image is 64 bytes, packed as itself (no worker here:
// the page path, wasm_pack_state, runs).
const stubModule = (app) => app.runIn(`
  globalThis.__forced = []; globalThis.__inits = [];
  globalThis.Module = {
    ccall: (fn, ret, types, args) => { __inits.push(args[0]); },
    _wasm_state_plain_size: () => 64,
    _wasm_state_size: () => 64,
    _wasm_state_data: () => 8,
    _wasm_pack_state: (ptr, len) => len,
    _wasm_load_state: () => { __loads = (globalThis.__loads || 0) + 1; return 1; },
    _wasm_flush_save: () => {},
    _malloc: () => 8, _free: () => {},
    memory: { buffer: new ArrayBuffer(256) },
  };
`);

const loaded = (app, name = "A.gba", romName = "rom.gba") => {
  app.api.currentOriginalName = name;
  app.api.currentRomName = romName;
};

const sigOf = (app, bytes) =>
  app.runIn(`saveSignature(new Uint8Array(${JSON.stringify([...bytes])}))`);

// Play `ms` and take the checkpoint that falls due.
const playAndCheckpoint = async (app, ms) => {
  app.runIn(`runPlayMs += ${ms}`);
  await app.runIn("takeCheckpoint()");
  await settle();
};

const hold = (app, op, key) => {
  const db = app.runIn("db");
  const realTx = db.transaction;
  const held = [];
  db.transaction = (...a) => {
    const tx = realTx(...a);
    const os = tx.objectStore;
    tx.objectStore = (...b) => {
      const store = os(...b);
      const real = store[op];
      store[op] = (...args) => {
        if ((op === "put" ? args[1] : args[0]) !== key) return real(...args);
        const r = {};
        held.push(() => {
          const inner = real(...args);
          inner.onsuccess = () => { r.result = inner.result; r.onsuccess?.(); };
          inner.onerror = () => { r.error = inner.error; r.onerror?.(); };
        });
        return r;
      };
      return store;
    };
    return tx;
  };
  return {
    get count() { return held.length; },
    release: () => { db.transaction = realTx; for (const f of held.splice(0)) f(); },
  };
};
const parked = async (gate) => {
  for (let i = 0; i < 80 && !gate.count; i++) await settle();
  assert.equal(gate.count, 1, "parked");
};

test("a session written while a checkpoint stores its battery is not written over (bug_ckpt_store_over_newer_session)", async () => {
  const app = await loadApp();
  stubModule(app);
  loaded(app);
  app.sandbox.FS.files.set("rom.sav", u8(1, 2, 3));   // a battery not yet stored
  const gate = hold(app, "put", "save:A.gba");
  app.runIn("runPlayMs = 61 * 1000");
  const late = app.runIn("takeCheckpoint()");
  await parked(gate);                                  // storeCheckpoint awaits persistSave
  app.runIn("sessionMoved = true");
  const menu = app.runIn("persistAutoState()"); // Main Menu also waits for its battery
  const newer = app.runIn("sessionSnapTs.get('A.gba')");
  gate.release();
  await Promise.all([late, menu]);
  for (let i = 0; i < 10; i++) await settle();
  assert.equal(app.idb.get("stateauto:A.gba").ts, newer, "the newer session stands");
});

test("a reset while a checkpoint stores its battery is not undone by it (bug_ckpt_store_undoes_session_reset)", async () => {
  const app = await loadApp();
  stubModule(app);
  loaded(app);
  app.sandbox.FS.files.set("rom.sav", u8(1, 2, 3));
  const gate = hold(app, "put", "save:A.gba");
  app.runIn("runPlayMs = 61 * 1000");
  const late = app.runIn("takeCheckpoint()");
  await parked(gate);
  await app.runIn("deleteKeys([autoStateKey('A.gba'), ...ckptKeys('A.gba')])");
  gate.release();
  await late;
  for (let i = 0; i < 10; i++) await settle();
  assert.equal(app.idb.get("stateauto:A.gba"), undefined, "the session stays deleted");
  assert.equal(app.idb.get("ckpts:A.gba"), undefined);
});

// Handoff.bug_fault_checkpoint_unresumable: a checkpoint taken just before a
// core fault reaches storeCheckpoint after it. Its `await persistSave` stores
// nothing (a faulted core's battery is not stored), so the session it carries
// would match no stored save: it is not stored either, and the Resume the
// player had (the last session, taken with the stored save) stays.
const faulted = async () => {
  const app = await loadApp();
  app.runIn(`
    globalThis.Module = {
      printErr: coreErr,
      _wasm_flush_save: () => {}, _loop_tick: () => {}, _setInput: () => {},
      _malloc: () => 8, _free: () => {}, memory: { buffer: new ArrayBuffer(256) },
    };`);
  loaded(app, "Kirby.gba");
  app.idb.set("save:Kirby.gba", u8(1, 1));
  const sig1 = sigOf(app, u8(1, 1));
  app.idb.set("stateauto:Kirby.gba", { bytes: u8(7, 7), ts: 50, saveSig: sig1, by: "here" });
  app.runIn(`lastSaveSigKey = "Kirby.gba"; lastSaveSig = ${JSON.stringify(sig1)};`);
  assert.ok(await app.runIn(`resumeSessionFor("Kirby.gba")`), "resumable before");
  return { app, sig1 };
};
const landAfterFault = async (app, saveSig) => {
  app.runIn(`sessionSnapTs.set("Kirby.gba", 100)`);
  await app.dispatchWin("error", { error: app.runIn(`new WebAssembly.RuntimeError("unreachable")`) });
  assert.equal(app.runIn("faultStopped"), true);
  app.context.__snap = { bytes: u8(9, 9), ts: 100, play: 0, saveSig, pic: null,
                         epoch: app.runIn(`sessionEpoch("Kirby.gba")`) };
  await app.runIn(`storeCheckpoint("Kirby.gba", __snap)`).catch(() => {});
  for (let i = 0; i < 8; i++) await settle();
};

test("a checkpoint landing after a core fault leaves the Resume it replaced " +
     "(bug_fault_checkpoint_unresumable)", async () => {
  const { app, sig1 } = await faulted();
  // The game saved in game, and the checkpoint was taken with that battery.
  app.sandbox.FS.files.set("rom.sav", u8(2, 2));
  await landAfterFault(app, sigOf(app, u8(2, 2)));
  eq(app.idb.get("save:Kirby.gba"), u8(1, 1), "the battery was not stored (faulted)");
  eq(app.idb.get("stateauto:Kirby.gba").saveSig, sig1, "nor the session taken with it");
  assert.ok(await app.runIn(`resumeSessionFor("Kirby.gba")`), "Resume still goes back in");
});

test("a checkpoint landing after a core fault with the battery already stored goes in", async () => {
  const { app, sig1 } = await faulted();
  app.sandbox.FS.files.set("rom.sav", u8(1, 1));
  await landAfterFault(app, sig1);
  eq(app.idb.get("stateauto:Kirby.gba").bytes, u8(9, 9), "the newer session");
  assert.ok(await app.runIn(`resumeSessionFor("Kirby.gba")`));
});

test("an aborted menu write keeps the previous picture and does not queue a session", async () => {
  const app = await loadApp();
  stubModule(app);
  loaded(app);
  app.api.syncState.connected = true;
  app.idb.set("sessionpic:A.gba", { ts: 1 });
  app.runIn("Module.memory.buffer = new ArrayBuffer(1024 * 1024); Module._wasm_fb_ptr = () => 128");
  const create = app.document.createElement.bind(app.document);
  let encoded = 0;
  app.document.createElement = (tag) => {
    const el = create(tag);
    if (tag === "canvas") el.toBlob = cb => { encoded++; cb(new Blob(["frame"])); };
    return el;
  };
  app.state.idbCommitError = (op, key) => key === "stateauto:A.gba" ? new Error("abort") : null;
  await app.runIn("persistAutoState()");
  await settle();
  assert.ok(encoded);
  assert.equal(app.idb.get("sessionpic:A.gba").ts, 1);
  assert.equal(app.api.syncState.queueUp.includes("stateauto:A.gba"), false);
  assert.equal(app.runIn("sessionMoved"), true);
  app.state.idbCommitError = null;
  await app.runIn("persistAutoState()");
  await settle();
  assert.ok(app.idb.get("stateauto:A.gba")?.bytes);
  assert.equal(app.idb.get("sessionpic:A.gba").ts, app.idb.get("stateauto:A.gba").ts);
  assert.ok(app.api.syncState.queueUp.includes("stateauto:A.gba"));
});

for (const newer of ["reset", "newer session"]) {
  test("a late session abort does not undo a " + newer, async () => {
    const app = await loadApp();
    stubModule(app);
    loaded(app);
    app.runIn("Date.now = () => 100");
    const gate = hold(app, "put", "stateauto:A.gba");
    const pending = app.runIn("persistAutoState()");
    await parked(gate);
    if (newer === "reset") {
      await app.runIn("deleteKeys([autoStateKey('A.gba')])");
    } else {
      app.runIn("sessionMoved = true; runPlayMs = 200");
    }
    let failed = false;
    app.state.idbCommitError = (op, key) => {
      if (!failed && op === "put" && key === "stateauto:A.gba") {
        failed = true;
        return new Error("abort");
      }
    };
    gate.release();
    if (newer !== "reset") await app.runIn("persistAutoState()");
    await pending;
    assert.ok(failed);
    assert.equal(app.runIn("sessionMoved"), false);
    assert.equal(app.idb.get("stateauto:A.gba")?.play, newer === "reset" ? undefined : 200);
  });
}

test("repeated battery aborts leave the old pair resumable and the new point in local history", async () => {
  const app = await loadApp();
  stubModule(app);
  loaded(app);
  app.sandbox.FS.files.set("rom.sav", u8(3));
  await playAndCheckpoint(app, MIN);
  const before = app.idb.get("stateauto:A.gba");
  app.api.syncState.connected = true;
  app.sandbox.FS.files.set("rom.sav", u8(15));
  let aborts = 0;
  app.state.idbCommitError = (op, key) => {
    if (op === "put" && key === "save:A.gba") { aborts++; return new Error("abort"); }
  };
  await playAndCheckpoint(app, MIN);
  assert.equal(aborts, 2, "one bounded retry");
  eq(app.idb.get("save:A.gba"), u8(3));
  assert.equal((await app.runIn("resumeSessionFor('A.gba')")).ts, before.ts);
  assert.equal(app.api.syncState.queueUp.includes("stateauto:A.gba"), false);
  assert.ok(app.idb.get("ckpts:A.gba").list.some(e => e.saveSig === sigOf(app, u8(15))));
  assert.equal(app.runIn("sessionMoved"), true);
  await app.runIn("persistAutoState()");
  assert.equal((await app.runIn("resumeSessionFor('A.gba')"))?.ts, before.ts, "menu keeps the old pair too");
});

test("a save made during compression wins and the older point stays local", async () => {
  const app = await loadApp();
  stubModule(app);
  loaded(app);
  app.api.syncState.connected = true;
  app.sandbox.FS.files.set("rom.sav", u8(3));
  const packing = app.runIn("takeCheckpoint()");
  app.sandbox.FS.files.set("rom.sav", u8(15));
  await packing;
  eq(app.idb.get("save:A.gba"), u8(15));
  assert.equal(app.idb.has("stateauto:A.gba"), false);
  assert.equal(app.idb.get("ckpts:A.gba").list[0].saveSig, sigOf(app, u8(3)));
  assert.equal(app.api.syncState.queueUp.includes("stateauto:A.gba"), false);
});

// Compressed while the game is renamed, here or by another device: the old
// name is no longer this game's, and a game without a save has no battery to
// tell the two apart by.
for (const [how, rename] of [["here", "renameGame('A.gba', 'B.gba')"],
                             ["by another device", "applyRemoteRename('A.gba', 'B.gba')"]]) {
  test("a checkpoint in flight when its game is renamed " + how + " is not stored under the old name", async () => {
    const app = await loadApp();
    stubModule(app);
    app.idb.set("rom:A.gba", { name: "A.gba", data: u8(1) });
    app.idb.set("recent", [{ name: "A.gba", ts: 1 }]);
    loaded(app);
    app.runIn("sessionSnapTs.set('A.gba', 500); globalThis.__epoch = sessionEpoch('A.gba')");
    assert.ok(await app.runIn(rename));
    assert.equal(app.api.currentOriginalName, "B.gba");
    app.api.syncState.connected = true;
    await app.runIn("storeCheckpoint('A.gba', { bytes: new Uint8Array([9]), ts: 500, play: 1, saveSig: null, epoch: __epoch })");
    for (let i = 0; i < 10; i++) await settle();
    assert.deepEqual([...app.idb.keys()].filter((k) => k.includes("A.gba")), []);
    assert.equal(app.runIn("sessionMoved"), true, "the moment is taken again under the new one");
  });
}
