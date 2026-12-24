// Save-data identity and deletion: the real romsWithSaveData / deleteSaveData /
// adoptSaveOnlyGames / linkSaveKey / key helpers from web/index.js.

import test from "node:test";
import assert from "node:assert/strict";
import { loadApp, u8, eq } from "./helpers.mjs";

test("key helpers use the full original name (extension included)", async () => {
  const { api } = await loadApp();
  assert.equal(api.romKey("X.gba"), "rom:X.gba");
  assert.equal(api.artKey("X.gba"), "art:X.gba");
  assert.equal(api.stateKey("X.gba"), "state:X.gba");
  assert.equal(api.linkSaveKey("X.gba", 0), "save:X.gba");
  assert.equal(api.linkSaveKey("X.gba", 1), "save:X.gba-p2");
  assert.equal(api.stripExt("X.gba"), "X");
});

test("romsWithSaveData folds -p2 saves and includes state-only games", async () => {
  const app = await loadApp();
  app.idb.set("save:A.gba", u8(1));
  app.idb.set("save:A.gba-p2", u8(2));      // folds into A.gba
  app.idb.set("save:B.gb-p2", u8(3));       // P2-only still surfaces B.gb
  app.idb.set("state:C.gbc", u8(4));        // state-only game
  app.idb.set("rom:D.gba", { name: "D.gba", data: u8(5) }); // rom-only: no save data
  app.idb.set("recent", []);
  eq(await app.api.romsWithSaveData(), ["A.gba", "B.gb", "C.gbc"]);
});

test("deleteSaveData wipes save, -p2 save, and state", async () => {
  const app = await loadApp();
  app.idb.set("save:A.gba", u8(1));
  app.idb.set("save:A.gba-p2", u8(2));
  app.idb.set("state:A.gba", u8(3));
  app.idb.set("rom:A.gba", { name: "A.gba", data: u8(9) });
  await app.api.deleteSaveData("A.gba");
  assert.equal(app.idb.get("save:A.gba"), undefined);
  assert.equal(app.idb.get("save:A.gba-p2"), undefined);
  assert.equal(app.idb.get("state:A.gba"), undefined);
  assert.ok(app.idb.get("rom:A.gba"), "ROM record untouched");
});

test("save data with no entry joins the library, last and claiming nothing", async () => {
  const app = await loadApp();
  app.idb.set("recent", [
    { name: "New.gba", ts: 3 },
    { name: "Old.gba", ts: 1 },
  ]);
  app.idb.set("save:Old.gba", u8(1));         // already in the library
  app.idb.set("save:Zebra.gb", u8(2));        // save with no entry
  app.idb.set("state:Alpha.gbc", u8(3));      // the same, state-only
  await app.api.adoptSaveOnlyGames();
  eq(app.idb.get("recent"), [
    { name: "New.gba", ts: 3 },
    { name: "Old.gba", ts: 1 },
    { name: "Alpha.gbc", ts: 0 },
    { name: "Zebra.gb", ts: 0 },
  ]);
  // Every boot runs it; the second finds them known.
  await app.api.adoptSaveOnlyGames();
  assert.equal(app.idb.get("recent").length, 4);
});

test("a game deleted on another device is not adopted back by its leftovers", async () => {
  const app = await loadApp();
  app.idb.set("recent", []);
  app.idb.set("save:Gone.gba", u8(1));
  app.api.syncState = { ...app.api.syncState, tomb: [{ name: "Gone.gba", ts: 5 }] };
  await app.api.adoptSaveOnlyGames();
  eq(app.idb.get("recent"), []);
});

test("isRomLoaded matches the single-player game and the link-mode ROM", async () => {
  const app = await loadApp();
  assert.equal(app.api.isRomLoaded("A.gba"), false);
  app.api.currentOriginalName = "A.gba";
  assert.equal(app.api.isRomLoaded("A.gba"), true);
  assert.equal(app.api.isRomLoaded("B.gba"), false);
  app.api.currentOriginalName = null;
  app.api.linkMode = true;
  app.runIn('linkRomEntry = { name: "L.gba" }');
  assert.equal(app.api.isRomLoaded("L.gba"), true);
  app.api.linkMode = false;
  assert.equal(app.api.isRomLoaded("L.gba"), false);
});

test("persistSave/restoreSave round-trip through the save: key", async () => {
  const app = await loadApp();
  app.sandbox.FS.files.set("rom.sav", u8(7, 7, 7));
  await app.api.persistSave("rom.gba", "Original Name.gba");
  eq(app.idb.get("save:Original Name.gba"), u8(7, 7, 7));

  app.sandbox.FS.files.delete("rom.sav");
  await app.api.restoreSave("rom.gba", "Original Name.gba");
  eq(app.sandbox.FS.files.get("rom.sav"), u8(7, 7, 7));
});

test("persistSave skips empty or missing FS saves", async () => {
  const app = await loadApp();
  await app.api.persistSave("rom.gba", "A.gba"); // no FS file
  assert.equal(app.idb.get("save:A.gba"), undefined);
  app.sandbox.FS.files.set("rom.sav", u8());
  await app.api.persistSave("rom.gba", "A.gba"); // empty FS file
  assert.equal(app.idb.get("save:A.gba"), undefined);
});

// One save stored while the next is already on its way in, and that one finds
// no room: what was stored still goes to Drive.
test("a stored save reaches Drive though the save after it does not fit", async () => {
  const app = await loadApp();
  app.api.syncState.connected = true;
  const full = Object.assign(new Error("full"), { name: "QuotaExceededError" });
  let puts = 0;
  app.state.idbFail = (op, key) => op === "put" && key === "save:A.gba" && ++puts > 1 ? full : null;
  app.sandbox.FS.files.set("rom.sav", u8(1));
  const first = app.api.persistSave("rom.gba", "A.gba");
  app.sandbox.FS.files.set("rom.sav", u8(2));
  const second = app.api.persistSave("rom.gba", "A.gba");
  assert.deepEqual([await first, await second], ["superseded", "full"]);
  eq(app.idb.get("save:A.gba"), u8(1));
  assert.ok(app.api.syncState.queueUp.includes("save:A.gba"));
});

test("a save stored as it is reset is not sent to Drive", async () => {
  const app = await loadApp();
  app.api.syncState.connected = true;
  app.sandbox.FS.files.set("rom.sav", u8(1));
  const put = app.api.persistSave("rom.gba", "A.gba");
  app.runIn("retireSavePuts('A.gba')");
  assert.equal(await put, "superseded");
  assert.ok(!app.api.syncState.queueUp.includes("save:A.gba"));
});

test("persistSave skips the IndexedDB write when the save is unchanged", async () => {
  const app = await loadApp();
  app.sandbox.FS.files.set("rom.sav", u8(1, 2, 3));
  await app.api.persistSave("rom.gba", "A.gba");
  eq(app.idb.get("save:A.gba"), u8(1, 2, 3));

  // An unchanged FS save must not rewrite the stored copy (dirty-check).
  app.idb.set("save:A.gba", u8(9, 9, 9));
  await app.api.persistSave("rom.gba", "A.gba");
  eq(app.idb.get("save:A.gba"), u8(9, 9, 9));

  app.sandbox.FS.files.set("rom.sav", u8(1, 2, 4));
  await app.api.persistSave("rom.gba", "A.gba");
  eq(app.idb.get("save:A.gba"), u8(1, 2, 4));

  await app.api.persistSave("rom.gba", "B.gba");
  eq(app.idb.get("save:B.gba"), u8(1, 2, 4));
});
