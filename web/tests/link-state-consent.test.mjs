// The player's own state (their save's names and progress) goes to the
// friend only once the friend's HELLO names the same game, or after the
// player's yes to a different one (netplay.js rbSendOurState; the model is
// tools/formal/WebState/LinkConsent.lean). Anyone can type a code, so a
// stranger who declines, or who never says, is sent nothing of it. Older
// builds send their state with their HELLO: that still links.

import test from "node:test";
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import vm from "node:vm";
import { loadApp, eq, settle } from "./helpers.mjs";

const NET_SOURCE =
  readFileSync(new URL("../sdputil.js", import.meta.url), "utf8") + "\n" +
  readFileSync(new URL("../netplay.js", import.meta.url), "utf8");

const STATE_BEGIN = 2, STATE_CHUNK = 3, NEED_ROM = 10;

const setup = async () => {
  const app = await loadApp();
  app.sandbox.location.hostname = "localhost";
  app.sandbox.navigator.onLine = true;
  app.sandbox.crypto = { getRandomValues: (a) => { a[0] = 0x1234; return a; } };
  app.sandbox.WebSocket = class { close() {} };
  app.sandbox.BroadcastChannel = class { postMessage() {} addEventListener() {} removeEventListener() {} close() {} };
  app.sandbox.document.querySelector = () => null;
  vm.runInContext(NET_SOURCE, app.context, { filename: "web/netplay.js" });
  // Our game and the friend's; a session past rbConnect (its HELLO gone) on
  // a channel that records the kinds sent.
  app.runIn(`
    globalThis.__ours = Uint8Array.from({ length: 300 }, (_, i) => (i * 5 + 1) & 255);
    globalThis.__theirs = Uint8Array.from({ length: 300 }, (_, i) => (i * 7 + 3) & 255);
    globalThis.__sent = [];
    net = { isHost: true, dc: { readyState: "open", send: (b) => __sent.push(new Uint8Array(b)[0]) },
            rb: { romId: rbRomId(__ours), romHash: rbHash(__ours), romBytes: __ours, romLen: 300,
                  localState: new Uint8Array(40000).fill(9), stateSent: false, remoteHello: false } };
    globalThis.__frame = (kind, body) => { const f = new Uint8Array(1 + body.length); f[0] = kind; f.set(body, 1); return f.buffer; };
    globalThis.__hello = (rom) => {
      const h = new ArrayBuffer(RB_HELLO_LEN), v = new DataView(h), id = rbRomId(rom);
      v.setUint8(0, RB_HELLO); v.setUint32(1, 1000); v.setUint32(5, rbHash(rom));
      v.setUint32(9, id.len); v.setUint32(13, id.crc); v.setUint32(17, id.fnv);
      return h;
    };
    // An older friend's state, sent with its HELLO.
    globalThis.__state = () => {
      const len = new Uint8Array(4); new DataView(len.buffer).setUint32(0, 10);
      rbMessage(__frame(RB_STATE_BEGIN, len));
      rbMessage(__frame(RB_STATE_CHUNK, new Uint8Array(10).fill(4)));
    };
  `);
  return app;
};
const sent = (app) => app.runIn(`[...__sent]`);
const states = (app) => sent(app).filter((k) => k === STATE_BEGIN || k === STATE_CHUNK).length;

test("the same game: ours goes once the friend's HELLO names it", async () => {
  const app = await setup();
  eq(sent(app), []);
  app.runIn(`rbMessage(__hello(__ours))`);
  eq(sent(app), [STATE_BEGIN, STATE_CHUNK, STATE_CHUNK, STATE_CHUNK]);
  assert.equal(app.runIn(`!!net.rb.needRom`), false);
});

test("a different game: nothing of ours goes, and after a no nothing ever does", async () => {
  const app = await setup();
  app.runIn(`rbMessage(__hello(__theirs)); __state()`);
  eq(sent(app), []);
  assert.equal(app.runIn(`net.rb.mismatchAsked`), true);
  eq(app.runIn(`[...net.rb.remoteState]`), new Array(10).fill(4), "an older friend's state waits in memory");
  // The friend asks for our game before the player has answered.
  app.runIn(`rbMessage(new Uint8Array([RB_NEED_ROM]).buffer)`);
  eq(sent(app), []);
  app.runIn(`rbMismatchAnswer(false)`);
  for (let i = 0; i < 4; i++) await settle();
  eq(sent(app), []);
});

test("a different game: the yes sends ours, then the game question's answer", async () => {
  const app = await setup();
  app.runIn(`rbMessage(__hello(__theirs)); __state()`);
  app.runIn(`rbMismatchAnswer(true)`);
  for (let i = 0; i < 6; i++) await settle(); // the held-game lookup
  assert.equal(states(app), 4);
  assert.equal(sent(app)[0], STATE_BEGIN, "the state goes first");
  assert.ok(sent(app).includes(NEED_ROM), "and we ask for the friend's game");
  app.runIn(`rbMismatchAnswer(true)`);
  assert.equal(states(app), 4, "once");
});

test("a second HELLO naming our game, after a different one, sends nothing", async () => {
  const app = await setup();
  app.runIn(`rbMessage(__hello(__theirs)); rbMessage(__hello(__ours))`);
  eq(sent(app), []);
  assert.equal(app.runIn(`net.rb.needRom`), true);
});
