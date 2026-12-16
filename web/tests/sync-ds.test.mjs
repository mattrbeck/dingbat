// DS games on Drive: they sync as the others do, their ROMs last and never
// beside a running DS game; and a save Drive never had is kept aside when
// another device's replaces it.
import test from "node:test";
import assert from "node:assert/strict";
import { loadApp, settle, eq, u8 } from "./helpers.mjs";
import { makeDrive, makeClock, useClock } from "./drivefake.mjs";

const ROM = u8(1, 2, 3, 4);
const device = async (drive, clock, files = {}) => {
  const app = await loadApp();
  useClock(app, clock);
  app.setFetch(drive.fetch);
  app.api.gdriveToken = "tok";
  app.api.gdriveTokenExp = clock.peek() + 3600e3;
  app.api.syncState = {
    queueUp: [], queueDel: [], queueRen: [], tomb: [], ren: [], delTs: {},
    sigs: {}, rmt: {}, acct: "a1", parked: {}, connected: true, email: "e@x",
  };
  for (const [k, v] of Object.entries(files)) app.idb.set(k, v);
  return app;
};
const pull = async (app) => { await app.api.pullSync(); await settle(); };
const flush = async (app) => { await app.api.flushSync(); await settle(); };
const held = (save) => ({
  recent: [{ name: "Game.nds", ts: 1 }],
  "rom:Game.nds": { name: "Game.nds", data: ROM },
  "save:Game.nds": save,
});

test("a DS game reaches Drive, and the account's other device lists and downloads it", async () => {
  const clock = makeClock();
  const drive = makeDrive({ clock });
  const a = await device(drive, clock, held(u8(1, 1, 1)));
  await pull(a);
  await flush(a);
  eq(drive.get("rom:Game.nds").bytes, ROM);
  eq(drive.get("save:Game.nds").bytes, u8(1, 1, 1));

  const b = await device(drive, clock);
  await pull(b);
  eq(b.idb.get("recent").map((r) => r.name), ["Game.nds"]);
  assert.equal(b.idb.get("rom:Game.nds"), undefined, "not until it is tapped");
  assert.equal(await b.api.downloadGame("Game.nds"), true);
  eq(b.idb.get("rom:Game.nds").data, ROM);
  eq(b.idb.get("save:Game.nds"), u8(1, 1, 1));
});

test("a DS ROM goes up after the rest, and not while a DS game runs", async () => {
  const clock = makeClock();
  const drive = makeDrive({ clock });
  const app = await device(drive, clock, held(u8(1, 1, 1)));
  app.api.syncState.queueUp = ["rom:Game.nds", "save:Game.nds"];
  app.api.currentRomName = "rom.nds";
  app.api.currentOriginalName = "Other.nds";
  await flush(app);
  assert.ok(drive.get("save:Game.nds"));
  assert.ok(!drive.get("rom:Game.nds"));
  eq(app.api.syncState.queueUp, ["rom:Game.nds"]);
  app.api.currentRomName = null;
  app.api.currentOriginalName = null;
  await flush(app);
  eq(drive.get("rom:Game.nds").bytes, ROM);
  eq(app.api.syncState.queueUp, []);
});

for (const ext of ["nds", "gba"]) {
  test(`a .${ext} save Drive never had is kept when another device's replaces it`, async () => {
    const clock = makeClock();
    const drive = makeDrive({ clock });
    const files = (save) => Object.fromEntries(Object.entries(held(save))
      .map(([k, v]) => [k.replace(".nds", "." + ext), v]));
    const game = "Game." + ext;
    const one = files(u8(1, 1, 1)); one.recent = [{ name: game, ts: 1 }];
    const two = files(u8(2, 2, 2)); two.recent = [{ name: game, ts: 1 }];
    const a = await device(drive, clock, one);
    const b = await device(drive, clock, two);
    await pull(a);
    await flush(a);
    await pull(b);
    eq(b.idb.get("save:" + game), u8(1, 1, 1));
    const kept = b.idb.get("oldsave:" + game);
    eq(kept.data, u8(2, 2, 2));
    assert.equal(kept.why, "replaced");
    assert.ok(b.toasts.some((t) => t.includes("has another device's save now")), b.toasts.join("|"));
  });
}

test("a save already on Drive is replaced without keeping a copy", async () => {
  const clock = makeClock();
  const drive = makeDrive({ clock });
  const a = await device(drive, clock, held(u8(1, 1, 1)));
  const b = await device(drive, clock, held(u8(1, 1, 1)));
  await pull(a); await flush(a);
  await pull(b); await flush(b);
  a.idb.set("save:Game.nds", u8(3, 3, 3));
  a.api.markUpload("save:Game.nds");
  await flush(a);
  await pull(b);
  eq(b.idb.get("save:Game.nds"), u8(3, 3, 3));
  assert.equal(b.idb.get("oldsave:Game.nds"), undefined);
});

test("an unsent save is kept over a record stamped by a clock ahead", async () => {
  const clock = makeClock();
  const drive = makeDrive({ clock });
  const a = await device(drive, clock, held(u8(1, 1, 1)));
  await pull(a); await flush(a);
  const b = await device(drive, clock, held(u8(2, 2, 2)));
  const ahead = clock.peek() + 3600e3;
  b.idb.set("oldsave:Game.nds", { data: u8(9), at: ahead, del: ahead, kept: ahead, why: "replaced" });
  await pull(b);
  eq(b.idb.get("save:Game.nds"), u8(1, 1, 1));
  eq(b.idb.get("oldsave:Game.nds").data, u8(2, 2, 2));
});

test("a game opened while Drive's save comes down keeps its save and its kept record", async () => {
  const clock = makeClock();
  const drive = makeDrive({ clock });
  const a = await device(drive, clock, held(u8(1, 1, 1)));
  await pull(a); await flush(a);
  const b = await device(drive, clock, held(u8(2, 2, 2)));
  const before = { data: u8(9), at: 1, del: clock.peek(), kept: 1, why: "deleted" };
  b.idb.set("oldsave:Game.nds", before);
  const id = drive.get("save:Game.nds").id;
  b.setFetch(async (url, opts) => {
    const res = await drive.fetch(url, opts);
    if (String(url).includes(id) && String(url).includes("alt=media")) {
      b.api.currentRomName = "rom.nds";
      b.api.currentOriginalName = "Game.nds";
    }
    return res;
  });
  await pull(b);
  eq(b.idb.get("save:Game.nds"), u8(2, 2, 2));
  eq(b.idb.get("oldsave:Game.nds").data, u8(9));
});
