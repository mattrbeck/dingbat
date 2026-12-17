// A friend's game that came over the link is held for two hours after the
// last link that used it (index.js expireHeldRoms, netplay.js rbHoldRom), so
// linking again soon answers have-rom instead of taking it again. It is
// never a library game or a Drive file, its bytes are measured again before
// use, and it is the first thing to go when storage runs out.

import test from "node:test";
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import vm from "node:vm";
import { loadApp, u8, eq, settle } from "./helpers.mjs";

const NET_SOURCE =
  readFileSync(new URL("../sdputil.js", import.meta.url), "utf8") + "\n" +
  readFileSync(new URL("../netplay.js", import.meta.url), "utf8");

const HOUR = 60 * 60 * 1000;
const HAVE_ROM = 9, NEED_ROM = 10;

const setup = async () => {
  const app = await loadApp();
  app.sandbox.location.hostname = "localhost"; // read at netplay.js module scope
  app.sandbox.navigator.onLine = true;
  app.sandbox.crypto = { getRandomValues: (a) => { a[0] = 0x1234; return a; } };
  app.sandbox.WebSocket = class { close() {} };
  app.sandbox.BroadcastChannel = class { postMessage() {} addEventListener() {} removeEventListener() {} close() {} };
  vm.runInContext(NET_SOURCE, app.context, { filename: "web/netplay.js" });
  // The friend's ROM, a channel that records what is sent, and a clock to
  // move.
  app.runIn(`
    globalThis.__skew = 0;
    { const real = Date.now; Date.now = () => real() + globalThis.__skew; }
    globalThis.__rom = Uint8Array.from({ length: 300 }, (_, i) => (i * 7 + 3) & 255);
    globalThis.__id = rbRomId(__rom);
    globalThis.__sent = [];
    globalThis.__link = () => {
      __sent.length = 0;
      net = { dc: { readyState: "open", send: (b) => __sent.push(b[0]) }, rb: {} };
      return net.rb;
    };
  `);
  return app;
};
const later = (app, ms) => app.runIn(`globalThis.__skew += ${ms}`);
const heldKeys = (app) => [...app.idb.keys()].filter((k) => String(k).startsWith("linkrom:"));
const answer = async (app) => {
  await app.runIn(`rbAnswerRom(__link(), __id)`);
  return app.runIn(`[...__sent]`);
};
// The friend's ROM arriving in two chunks after its begin, on a new link
// whose games differ; `agreed`: this player has already said yes.
const sendRom = (app) => app.runIn(`
  {
    const frame = (kind, body) => { const f = new Uint8Array(1 + body.length); f[0] = kind; f.set(body, 1); return f.buffer; };
    const len = new Uint8Array(4); new DataView(len.buffer).setUint32(0, __rom.length);
    rbMessage(frame(RB_ROM_BEGIN, len));
    rbMessage(frame(RB_ROM_CHUNK, __rom.subarray(0, 100)));
    rbMessage(frame(RB_ROM_CHUNK, __rom.subarray(100)));
  }
`);
const receive = async (app, agreed = true) => {
  app.runIn(`Object.assign(__link(), { remoteRomId: __id, remoteRomHash: rbHash(__rom), needRom: true,
                                         mismatchAsked: true, mismatchOk: ${agreed} })`);
  sendRom(app);
  for (let i = 0; i < 6; i++) await settle();
};

test("a game that came over is held, and the next link has it", async () => {
  const app = await setup();
  eq(await answer(app), [NEED_ROM]);
  await receive(app);
  assert.equal(heldKeys(app).length, 1);
  eq(app.idb.get(heldKeys(app)[0]), app.runIn(`__rom`));

  eq(await answer(app), [HAVE_ROM]);
  eq(app.runIn(`net.rb.remoteRom`), app.runIn(`__rom`));
  assert.equal(app.runIn(`net.rb.heldKey`), heldKeys(app)[0]);
});

test("a held game is not a library game and not a Drive file", async () => {
  const app = await setup();
  await receive(app);
  const key = heldKeys(app)[0];
  eq((app.idb.get("recent") || []).map((r) => r.name), []);
  assert.equal(app.runIn(`parseDriveFileName(${JSON.stringify(key)})`), null);
  assert.equal(app.runIn(`parseDriveFileName(HELD_ROMS_KEY)`), null);
  eq([...(await app.runIn(`localRomSet()`))], []);
});

test("two hours after its last link it is gone", async () => {
  const app = await setup();
  await receive(app);
  later(app, 2 * HOUR - 1000);
  await app.runIn(`expireHeldRoms()`);
  assert.equal(heldKeys(app).length, 1, "still inside the two hours");
  later(app, 2000);
  eq(await answer(app), [NEED_ROM]);
  eq(heldKeys(app), []);
  eq(app.idb.get("linkromheld"), {});
});

test("a link that uses it starts the two hours again, and so does its end", async () => {
  const app = await setup();
  await receive(app);
  later(app, 1.5 * HOUR);
  eq(await answer(app), [HAVE_ROM]);
  later(app, 1.5 * HOUR);
  eq(await answer(app), [HAVE_ROM], "three hours after it came, ninety minutes after its last link");

  // The session ends an hour and a half on: the clock runs from there.
  later(app, 1.5 * HOUR);
  await app.runIn(`netShutdown()`);
  for (let i = 0; i < 6; i++) await settle();
  later(app, 1.5 * HOUR);
  eq(await answer(app), [HAVE_ROM]);
});

test("bytes that are no longer the game named are not used", async () => {
  const app = await setup();
  await receive(app);
  const key = heldKeys(app)[0];
  const bad = Uint8Array.from(app.idb.get(key));
  bad[7] ^= 1;
  app.idb.set(key, bad);
  eq(await answer(app), [NEED_ROM]);
  eq(heldKeys(app), []);
});

test("a clock set back does not keep it for ever", async () => {
  const app = await setup();
  await receive(app);
  later(app, -3 * HOUR);
  eq(await answer(app), [NEED_ROM]);
  eq(heldKeys(app), []);
});

test("an older build's game (no whole-ROM name) is not held", async () => {
  const app = await setup();
  app.runIn(`
    Object.assign(__link(), { remoteRomId: null, remoteRomHash: rbHash(__rom), needRom: true, mismatchOk: true });
    const f = new Uint8Array(1 + __rom.length); f[0] = RB_ROM_CHUNK; f.set(__rom, 1);
    const b = new Uint8Array(5); b[0] = RB_ROM_BEGIN; new DataView(b.buffer).setUint32(1, __rom.length);
    rbMessage(b.buffer); rbMessage(f.buffer);
  `);
  for (let i = 0; i < 6; i++) await settle();
  eq(app.runIn(`net.rb.remoteRom`), app.runIn(`__rom`));
  eq(heldKeys(app), []);
});

test("storage with no room does not keep it, and the link goes on", async () => {
  const app = await setup();
  app.state.idbFail = (op, key) => op === "put" && String(key).startsWith("linkrom:")
    ? Object.assign(new Error("full"), { name: "QuotaExceededError" }) : false;
  await receive(app);
  eq(app.runIn(`net.rb.remoteRom`), app.runIn(`__rom`));
  eq(heldKeys(app), []);
});

test("storage running out: a held game goes before anything of the player's", async () => {
  const app = await setup();
  await receive(app);
  await app.api.addRecentRom("Mine.gba", u8(0, 0, 0, 0xea, 1));
  let refused = 0;
  app.state.idbFail = (op, key) => op === "put" && key === "save:Mine.gba" && refused++ === 0
    ? Object.assign(new Error("full"), { name: "QuotaExceededError" }) : false;
  assert.equal(await app.runIn(`dbPutRoomy("save:Mine.gba", new Uint8Array([1, 2]), "Mine.gba")`), true);
  eq(heldKeys(app), []);
  assert.ok(app.idb.has("rom:Mine.gba"), "the player's game stays");
  eq(app.idb.get("save:Mine.gba"), u8(1, 2));
});

test("a game that came before the player's yes waits in memory, and is held only once they agree", async () => {
  const app = await setup();
  await receive(app, false);
  eq(app.runIn(`net.rb.remoteRom`), app.runIn(`__rom`));
  eq(heldKeys(app), []);
  app.sandbox.document.querySelector = () => null;
  app.runIn(`rbMismatchAnswer(true)`);
  for (let i = 0; i < 6; i++) await settle();
  assert.equal(heldKeys(app).length, 1);
});

test("a friend cannot send a game when the games match, or a second one", async () => {
  const app = await setup();
  app.runIn(`Object.assign(__link(), { remoteRomId: __id, remoteRomHash: rbHash(__rom) })`);
  sendRom(app);
  for (let i = 0; i < 6; i++) await settle();
  eq(app.runIn(`net.rb.remoteRom ?? null`), null);
  eq(heldKeys(app), []);

  await receive(app);
  assert.equal(heldKeys(app).length, 1);
  const before = app.runIn(`net.rb.remoteRom`);
  sendRom(app);
  for (let i = 0; i < 6; i++) await settle();
  assert.equal(app.runIn(`net.rb.remoteRom`), before);
  eq(app.runIn(`net.rb.romBuf ?? null`), null);

  // Once the session starts it lets go of both buffers: still no more.
  app.runIn(`Object.assign(net.rb, { inited: true, remoteRom: null, romBuf: null })`);
  sendRom(app);
  for (let i = 0; i < 6; i++) await settle();
  eq(app.runIn(`net.rb.romBuf ?? null`), null);
  eq(app.runIn(`net.rb.remoteRom ?? null`), null);
});
