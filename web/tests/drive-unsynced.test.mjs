// A game added here from its file whose name this account's Drive already has
// a game by: what the account has stays its own until this device has seen it.

import test from "node:test";
import assert from "node:assert/strict";
import { webcrypto } from "node:crypto";
import { loadApp, u8, settle } from "./helpers.mjs";
import { makeDrive } from "./drivefake.mjs";

const GAME = "Test.gb";
const ROM = "rom:" + GAME, SAVE = "save:" + GAME, KEPT = "oldsave:" + GAME;
const rom = u8(1, 2, 3, 4), otherRom = u8(9, 9);

const accountDrive = () => makeDrive({ seed: {
  library: { recents: [{ name: GAME, ts: 1 }], tomb: [], ren: [] }, [ROM]: rom, [SAVE]: u8(99),
}});
const device = async (drive) => {
  const app = await loadApp();
  app.sandbox.crypto = webcrypto;
  app.idb.set("recent", []);
  app.setFetch(drive.fetch);
  Object.assign(app.api.syncState, { connected: true, acct: "a1" });
  app.api.gdriveToken = "test";
  app.api.gdriveTokenExp = Date.now() + 3600e3;
  return app;
};
const drain = async () => { for (let i = 0; i < 10; i++) await settle(); };
const add = async (app, bytes = rom, name = GAME) => { await app.runIn("addRecentRom")(name, bytes, null); await settle(); };
const saves = async (app, byte) => {
  app.sandbox.FS.files.set("rom.sav", u8(byte));
  app.api.currentOriginalName = GAME;
  app.api.currentRomName = "rom.gb";
  await app.runIn("persistSave(currentRomName, currentOriginalName)");
};
const closed = (app) => { app.api.currentOriginalName = app.api.currentRomName = null; };
const flush = async (app) => { await app.api.flushSync(); await drain(); };
const sync = async (app) => { await app.runIn("runFullSync()"); await drain(); };
const rename = async (app, from, to) => (await app.runIn("renameGame")(from, to)).ok;
const tick = () => new Promise((r) => setTimeout(r, 5));
const at = (drive, key) => drive.get(key)?.bytes[0];

for (const playing of [false, true]) {
  test("the file of a game only on Drive, added and saved in, does not replace its save" +
       (playing ? " while it is played" : ""), async () => {
    const drive = accountDrive();
    const app = await device(drive);
    await app.api.pullSync();
    await settle();
    await add(app);
    await flush(app);
    await saves(app, 10);
    if (!playing) closed(app);
    await flush(app);
    assert.equal(at(drive, SAVE), 99);
    if (playing) {
      assert.equal(app.idb.get(SAVE)?.[0], 10, "the game being played keeps its save until asked");
    } else {
      assert.equal(app.idb.get(SAVE)?.[0], 99);
      assert.equal(app.idb.get(KEPT)?.data[0], 10, "this one is kept to restore");
    }
  });
}

test("a save held back is not a sync under way", async () => {
  const app = await device(accountDrive());
  await add(app);
  await saves(app, 10);
  await sync(app);
  assert.ok(app.api.syncState.queueUp.includes(SAVE));
  assert.notEqual(app.runIn("syncStatus"), "syncing");
  assert.equal(app.runIn("heroSyncWord")(GAME), "Not synced yet");
});

test("a save of a game that has synced here goes up as ever", async () => {
  const drive = accountDrive();
  const app = await device(drive);
  await add(app);
  await sync(app);
  assert.equal(app.idb.get(SAVE)?.[0], 99);
  await saves(app, 10);
  await flush(app);
  assert.equal(at(drive, SAVE), 10);
});

test("a game renamed before its first sync leaves the account's own under the old name", async () => {
  const drive = accountDrive();
  const app = await device(drive);
  await add(app);
  app.idb.set(SAVE, u8(10));
  assert.equal(await rename(app, GAME, "Mine.gb"), true);
  await sync(app);
  assert.equal(at(drive, SAVE), 99);
  assert.equal(at(drive, "save:Mine.gb"), 10);
  assert.equal(app.idb.get("save:Mine.gb")?.[0], 10);
});

test("another ROM of the same name, held through a pull and then renamed, leaves the account's own", async () => {
  const drive = accountDrive();
  const app = await device(drive);
  await add(app, otherRom);
  app.idb.set(SAVE, u8(10));
  app.runIn("loadingName = 'Test.gb'");
  await app.api.pullSync();
  await settle();
  app.runIn("loadingName = null");
  assert.equal(await rename(app, GAME, "Mine.gb"), true);
  await sync(app);
  assert.deepEqual([at(drive, SAVE), at(drive, ROM)], [99, 1]);
  assert.deepEqual([at(drive, "save:Mine.gb"), at(drive, "rom:Mine.gb")], [10, 9]);
});

test("a game renamed while its first upload is on the wire goes up once, under the new name", async () => {
  const drive = makeDrive({ seed: { library: { recents: [], tomb: [], ren: [] } } });
  const app = await device(drive);
  await add(app);
  app.runIn("markGameUpload")(GAME);
  await settle();
  const gate = drive.hold((e) => e.url.includes("/upload/drive/v3/files"));
  const flushing = app.api.flushSync();
  await gate.reached;
  assert.equal(await rename(app, GAME, "Mine.gb"), true);
  gate.release();
  await flushing;
  await sync(app);
  await sync(app);
  assert.deepEqual(drive.names(), ["rom:Mine.gb"]);
  assert.equal(app.idb.get("recent").map((r) => r.name).join(), "Mine.gb");
});

test("a reset of another ROM of the same name that cannot move aside yet spares the account's save", async () => {
  const drive = accountDrive();
  const app = await device(drive);
  await add(app, otherRom);
  app.idb.set(SAVE, u8(10));
  await app.runIn("resetGameSaves")(GAME);
  app.runIn("loadingName = 'Test.gb'");
  await flush(app);
  assert.equal(at(drive, SAVE), 99);
  app.runIn("loadingName = null");
  await sync(app);
  assert.equal(at(drive, SAVE), 99);
});

test("another ROM of the same name does not move onto a name that was deleted", async () => {
  const drive = accountDrive();
  const app = await device(drive);
  await add(app, rom, "Test (2).gb");
  await sync(app);
  await tick();
  await app.runIn("deleteGameEverywhere")("Test (2).gb");
  await flush(app);
  await tick();
  await add(app, otherRom);
  app.idb.set(SAVE, u8(10));
  app.runIn("markUpload")(SAVE);
  await flush(app);
  await sync(app);
  assert.equal(at(drive, SAVE), 99);
  assert.equal(at(drive, "save:Test (3).gb"), 10);
  assert.equal(app.idb.get("save:Test (3).gb")?.[0], 10);
});

test("a game moved aside cannot be renamed back over the account's", async () => {
  const drive = accountDrive();
  const app = await device(drive);
  await add(app, otherRom);
  app.idb.set(SAVE, u8(10));
  app.runIn("markUpload")(SAVE);
  await flush(app);
  assert.equal(app.idb.get("save:Test (2).gb")?.[0], 10);
  assert.equal(await rename(app, "Test (2).gb", GAME), false);
  await sync(app);
  assert.equal(at(drive, SAVE), 99);
  assert.equal(at(drive, "save:Test (2).gb"), 10);
});
