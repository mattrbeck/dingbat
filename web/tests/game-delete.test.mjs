// "Delete everything for this game": pins what is left behind. Assertions
// enumerate every key the app stores and the exact set that remains, so a
// new per-game record the delete paths don't know about shows up as residue
// (as stateauto:<game> and cheats:<game> once did).

import test from "node:test";
import assert from "node:assert/strict";
import { loadApp, jsonRes, bytesRes, u8, eq, settle } from "./helpers.mjs";

// ── The inventory ───────────────────────────────────────────────────────────

// Every IndexedDB record web/index.js writes that is not tied to one game.
const GLOBAL_KEYS = [
  "recent", "roms_sort", "gdrive_sync", "prints", "bios:gba", "bios:gbc",
  "system", "audio", "colorCorrect", "video", "keybindings", "large-controls",
  "opaque-controls", "landscape-buttons", "control-style", "joystick-mode", "hide-touch-on-gamepad",
  "runahead", "gb-palette", "thumbs_offered", "playing", "crashes", "lastgasp",
  "romsizes", "thumbsblank", "thumbs-drive",
];

// Every IndexedDB key web/index.js writes for one game. Spelled out, not
// imported: the "index.js agrees with this list" test ties the two together.
const perGameKeys = (n) => [
  "rom:" + n,                 // the ROM image
  "art:" + n,                 // box art pulled out of the zip it arrived in
  "frame:" + n,               // the last screen shown: the library thumbnail
  "save:" + n,                // battery save
  "save:" + n + "-p2",        // the 2P link partner's battery save
  "stateauto:" + n,           // auto-resume snapshot ("Resume" toast)
  "sessionpic:" + n,          // the snapshot's own picture, for its flight
  "cheats:" + n,              // this game's cheat list
  "restore:" + n,
  "oldsave:" + n,             // a save kept from before the game was deleted
  // Earlier moments (checkpoints): their index and nine slots. This device only.
  "ckpts:" + n,
  ...[0, 1, 2, 3, 4, 5, 6, 7, 8].map((s) => "ckpt" + s + ":" + n),
  // Nine save-state slots; slot 0 is the legacy un-suffixed key pair.
  "state:" + n, "statemeta:" + n,
  ...[1, 2, 3, 4, 5, 6, 7, 8].flatMap((s) =>
    ["state:" + n + ":slot" + s, "statemeta:" + n + ":slot" + s]),
];

// The keys Drive mirrors (what parseDriveFileName recognises).
const syncableKeys = (n) =>
  perGameKeys(n).filter((k) =>
    !k.startsWith("restore:") && !k.startsWith("art:") && !k.startsWith("sessionpic:") &&
    !k.startsWith("cheats:") && !/^ckpts?\d*:/.test(k));
// ...of which the save data: everything mirrored but the ROM, its picture,
// a kept save (a way back, which a save reset leaves) and the session (its
// own group, mirrored too).
const saveKeys = (n) =>
  syncableKeys(n).filter((k) => !k.startsWith("rom:") && !k.startsWith("frame:") &&
                                !k.startsWith("oldsave:") && !k.startsWith("stateauto:"));

// A plausible stored value per key shape (statemeta object, cheats text, bytes).
const seedValue = (key, name) => {
  if (key.startsWith("rom:")) return { name, data: u8(1, 2, 3, 4, 5, 6, 7, 8) };
  if (key.startsWith("statemeta:")) return { thumb: "data:image/png;base64,AA==", ts: 1000 };
  if (key.startsWith("stateauto:")) return { bytes: u8(5, 5, 5, 5), ts: 1000 };
  if (key.startsWith("sessionpic:")) return { ts: 1000, blob: u8(9, 9) };
  if (key.startsWith("ckpts:")) return { play: 60000, list: [{ slot: 0, ts: 1000, play: 60000, saveSig: null }] };
  if (/^ckpt\d+:/.test(key)) return { bytes: u8(5, 5), ts: 1000, play: 60000, saveSig: null, pic: null };
  if (key.startsWith("cheats:")) return "[x] Infinite HP\n01ABCD01\n";
  // Deleted just now: within its 30 days, so no pull expires it.
  if (key.startsWith("oldsave:")) return { data: u8(6, 6), at: 900, del: Date.now(), kept: 900, why: "deleted" };
  return u8(7, 7);
};

const seedGame = (app, name) => {
  for (const k of perGameKeys(name)) app.idb.set(k, seedValue(k, name));
};

const seedGlobals = (app, games) => {
  for (const k of GLOBAL_KEYS) app.idb.set(k, { stub: k });
  app.idb.set("recent", games.map((n, i) => ({ name: n, ts: 10 - i })));
};

const keysLeft = (app) => [...app.idb.keys()].sort();
const sorted = (a) => [...a].sort();

// ── Drive fakes ─────────────────────────────────────────────────────────────

const FILES_URL = "https://www.googleapis.com/drive/v3/files";

const makeDrive = (seed = {}) => {
  const byName = new Map();
  let idc = 0;
  for (const [n, b] of Object.entries(seed)) {
    byName.set(n, { id: "f" + idc++, name: n, bytes: b });
  }
  const deleted = [];
  const fetch = async (url, opts = {}) => {
    url = String(url);
    const method = opts.method || "GET";
    if (url.startsWith(FILES_URL + "?spaces=appDataFolder")) {
      return jsonRes({ files: [...byName.values()].map((f) => ({
        id: f.id, name: f.name, size: String(f.bytes.length),
        modifiedTime: "2026-01-01T00:00:00Z",
      })) });
    }
    const dm = url.match(/\/drive\/v3\/files\/([^/?]+)\?alt=media/);
    if (dm && method === "GET") {
      const f = [...byName.values()].find((x) => x.id === dm[1]);
      return bytesRes(f ? f.bytes : u8());
    }
    const del = url.match(/\/drive\/v3\/files\/([^/?]+)$/);
    if (del && method === "DELETE") {
      const ent = [...byName.entries()].find(([, x]) => x.id === del[1]);
      if (ent) { deleted.push(ent[0]); byName.delete(ent[0]); }
      return jsonRes({}, 204);
    }
    return jsonRes({ id: "up" });
  };
  return { byName, deleted, fetch };
};

const signIn = (app, sigs = {}) => {
  app.api.gdriveToken = "test-token";
  app.api.syncState =
    { queueUp: [], queueDel: [], queueRen: [], tomb: [], ren: [], sigs, rmt: {}, connected: true };
};

// ── index.js agrees with the inventory above ────────────────────────────────

test("index.js's perGameKeys is exactly the per-game inventory this file pins", async () => {
  const app = await loadApp();
  // allPerGameKeys is what both destructive paths enumerate from.
  eq(sorted(app.runIn("allPerGameKeys('A.gba')")), sorted(perGameKeys("A.gba")));

  const groups = app.runIn("perGameKeys('A.gba')");
  eq(sorted(groups.bytes), ["art:A.gba", "frame:A.gba", "rom:A.gba"]);
  eq(groups.session, ["stateauto:A.gba", "sessionpic:A.gba"],
    "the resume snapshot and its picture are their own group");
  eq(groups.checkpoints, ["ckpts:A.gba",
    ...[0, 1, 2, 3, 4, 5, 6, 7, 8].map((s) => "ckpt" + s + ":A.gba")],
    "the earlier moments are their own group");
  eq(groups.prefs, ["cheats:A.gba"]);
  eq(groups.kept, ["oldsave:A.gba"], "a kept save is its own group");
  eq(sorted(groups.saves), sorted(saveKeys("A.gba")));
});

// ── Delete ──────────────────────────────────────────────────────────────────

test("Delete leaves nothing at all behind for the game (signed out)", async () => {
  const app = await loadApp();
  app.api.gdriveToken = null;
  seedGlobals(app, ["A.gba", "B.gb"]);
  seedGame(app, "A.gba");
  seedGame(app, "B.gb"); // bystander: must survive untouched

  await app.api.deleteGameEverywhere("A.gba");
  await settle();

  eq(keysLeft(app), sorted([...GLOBAL_KEYS, ...perGameKeys("B.gb")]),
    "every record keyed to A.gba is gone, and only those");
  eq((app.idb.get("recent") || []).map((r) => r.name), ["B.gb"],
    "and its library entry with them");
  for (const k of perGameKeys("B.gb")) {
    assert.ok(app.idb.get(k), "the other game's " + k + " survived");
  }
});

test("Delete takes the resume snapshot and the cheats — the reported bug", async () => {
  const app = await loadApp();
  app.api.gdriveToken = null;
  seedGlobals(app, ["A.gba"]);
  seedGame(app, "A.gba");

  await app.api.deleteGameEverywhere("A.gba");
  await settle();
  assert.equal(app.idb.get("stateauto:A.gba"), undefined,
    'no "Last session saved … Resume" data left');
  assert.equal(app.idb.get("cheats:A.gba"), undefined, "no cheats left");
});

test("a deleted game offers no Resume, no cheats, and no save states", async () => {
  const app = await loadApp();
  app.api.gdriveToken = null;
  seedGlobals(app, ["A.gba"]);
  seedGame(app, "A.gba");
  app.api.currentOriginalName = "A.gba";
  // The snapshot was taken with the seeded battery save, so it is offered.
  app.idb.get("stateauto:A.gba").saveSig = app.runIn("saveSignature(new Uint8Array([7, 7]))");

  // An "offer" is a .toast-item with a tappable action; .leaving ones are retired.
  const toast = app.document.getElementById("toast");
  const offer = () => {
    const pill = toast.children.find((c) =>
      c.classList.contains("has-action") && !c.classList.contains("leaving"));
    return pill ? pill.children.map((c) => c.textContent).join(" ") : null;
  };
  const clearToast = () => app.runIn("toastItems.slice().forEach(dismissToast)");

  // Positive control.
  await app.runIn("offerAutoResume()");
  assert.match(offer() || "", /Resume/, "the Resume offer appears while the data exists");
  await app.api.restoreCheats();
  assert.equal(app.api.cheatList.length, 1, "the cheat is loaded");
  await app.runIn("renderStatesGrid()");
  eq(app.runIn("slotHasState"), new Array(9).fill(true), "all nine slots list");

  clearToast();
  await app.api.deleteGameEverywhere("A.gba");
  await settle();

  // Gone but still "loaded": every offer reads keys off currentOriginalName.
  await app.runIn("offerAutoResume()");
  assert.equal(offer(), null, "no Resume offer for a deleted game");
  await app.api.restoreCheats();
  eq(app.api.cheatList, [], "no cheats to apply");
  await app.runIn("renderStatesGrid()");
  eq(app.runIn("slotHasState"), new Array(9).fill(false), "no save states to list");
});

test("Delete mirrors to Drive: every synced key queued, tombstone raised", async () => {
  const app = await loadApp();
  const drive = makeDrive();
  app.setFetch(drive.fetch);
  signIn(app);
  seedGlobals(app, ["A.gba"]);
  seedGame(app, "A.gba");

  await app.api.deleteGameEverywhere("A.gba");
  await settle();

  eq(sorted(app.api.syncState.queueDel), sorted(syncableKeys("A.gba")),
    "exactly the keys Drive holds are queued for remote deletion");
  // The local-only three must not be queued: Drive could never satisfy them.
  for (const k of ["art:A.gba", "sessionpic:A.gba", "cheats:A.gba"]) {
    assert.ok(!app.api.syncState.queueDel.includes(k), k + " is not a Drive file");
  }
  eq(app.api.syncState.tomb.map((t) => t.name), ["A.gba"],
    "and the tombstone tells the other devices to drop it too");
  eq(keysLeft(app), sorted(GLOBAL_KEYS), "locally, nothing of A.gba is left");
});

test("a game deleted on another device is wiped just as completely here", async () => {
  const app = await loadApp();
  const drive = makeDrive({
    library: new TextEncoder().encode(JSON.stringify({
      recents: [{ name: "B.gb", ts: 9 }],
      tomb: [{ name: "A.gba", ts: 1e12 }],
    })),
  });
  app.setFetch(drive.fetch);
  signIn(app);
  seedGlobals(app, ["A.gba", "B.gb"]);
  seedGame(app, "A.gba");
  seedGame(app, "B.gb");

  const pull = app.api.pullSync({ silent: true });
  // The "removed on another device" modal defaults to Continue on dismiss.
  for (let i = 0; i < 50; i++) {
    if (app.document.body.children.some(
      (c) => String(c.className).includes("sync-modal"))) break;
    await settle();
  }
  await app.dispatchDoc("keydown", { key: "Escape" });
  await pull;
  await settle();

  for (const k of perGameKeys("A.gba")) {
    assert.equal(app.idb.get(k), undefined,
      k + " survived a tombstone — the pull path must wipe what Delete wipes");
  }
  for (const k of perGameKeys("B.gb")) {
    assert.ok(app.idb.get(k), "the game that was not deleted kept its " + k);
  }
});

// ── Remove from device ──────────────────────────────────────────────────────
// Frees this device's copy only: keeps everything irreplaceable, never
// touches Drive.

test("Remove from device frees the ROM-shaped data and keeps every save", async () => {
  const app = await loadApp();
  const drive = makeDrive({ "rom:A.gba": u8(1, 2, 3), "save:A.gba": u8(7, 7) });
  app.setFetch(drive.fetch);
  signIn(app, { "rom:A.gba": "sig" });
  seedGlobals(app, ["A.gba", "B.gb"]);
  seedGame(app, "A.gba");
  seedGame(app, "B.gb");

  assert.equal(await app.api.removeGameFromDevice("A.gba"), true);
  await settle();

  // The picture stays: it is on Drive, and the Drive-only tile keeps its face.
  const freed = ["rom:A.gba", "art:A.gba", "stateauto:A.gba", "sessionpic:A.gba",
                 ...perGameKeys("A.gba").filter((k) => /^ckpts?\d*:/.test(k))];
  const kept = perGameKeys("A.gba").filter((k) => !freed.includes(k));
  eq(keysLeft(app),
    sorted([...GLOBAL_KEYS, ...kept, ...perGameKeys("B.gb")]),
    "exactly the re-downloadable bulk is freed; everything else stays");
  for (const k of kept) assert.ok(app.idb.get(k), k + " must survive a local eviction");
  assert.ok(app.idb.get("cheats:A.gba"),
    "cheats are bytes and are not on Drive — evicting them could only lose work");
});

test("Remove from device leaves the Drive side completely intact", async () => {
  const app = await loadApp();
  const drive = makeDrive({ "rom:A.gba": u8(1, 2, 3), "save:A.gba": u8(7, 7),
    "state:A.gba": u8(6) });
  app.setFetch(drive.fetch);
  signIn(app, { "rom:A.gba": "sig" });
  seedGlobals(app, ["A.gba"]);
  seedGame(app, "A.gba");

  await app.api.removeGameFromDevice("A.gba");
  await settle();

  eq(drive.deleted, [], "nothing was deleted from Drive");
  eq(sorted(drive.byName.keys()), sorted(["rom:A.gba", "save:A.gba", "state:A.gba"]),
    "the cloud copy is exactly as it was — this is what makes the game come back");
  eq(app.api.syncState.tomb, [], "no tombstone: the other devices keep the game");
  eq(app.api.syncState.queueDel, [], "and nothing is queued to delete remotely");
  eq((app.idb.get("recent") || []).map((r) => r.name), ["A.gba"],
    "the library entry stays, so the game still has a (Drive-only) tile");
  // The saves that stay are pushed up first.
  for (const k of ["save:A.gba", "save:A.gba-p2", "state:A.gba"]) {
    assert.ok(app.api.syncState.queueUp.includes(k), k + " queued for backup");
  }
  assert.ok(!app.api.syncState.queueUp.includes("rom:A.gba"),
    "the ROM we just freed is not re-queued");
});

// ── Cleanup for snapshots older builds already orphaned ─────────────────────

test("orphaned resume snapshots are swept, live ones are not", async () => {
  const app = await loadApp();
  app.idb.set("recent", [{ name: "Cloud.gba", ts: 2 }]);   // Drive-only tile
  app.idb.set("rom:Here.gb", { name: "Here.gb", data: u8(1) }); // stored, not in recents
  for (const n of ["Cloud.gba", "Here.gb", "Deleted.gba"]) {
    app.idb.set("stateauto:" + n, { bytes: u8(1), ts: 5 });
  }
  app.idb.set("cheats:Deleted.gba", "[x] c\n01ABCD01\n");

  await app.runIn("sweepOrphanedAutoStates()");
  await settle();

  assert.equal(app.idb.get("stateauto:Deleted.gba"), undefined,
    "a snapshot for a game that is neither stored nor in the library is dead");
  assert.ok(app.idb.get("stateauto:Cloud.gba"),
    "a Drive-only game has no rom: record but is still launchable");
  assert.ok(app.idb.get("stateauto:Here.gb"), "and neither is a stored ROM touched");
  assert.ok(app.idb.get("cheats:Deleted.gba"),
    "cheats the user typed are kept even when orphaned — the sweep is snapshots only");
});

// ── Reset (the third, non-destructive-to-the-ROM path) ──────────────────────

test("Reset drops the resume snapshot with the saves it duplicates", async () => {
  const app = await loadApp();
  app.api.gdriveToken = null;
  seedGlobals(app, ["A.gba"]);
  seedGame(app, "A.gba");

  await app.api.resetGameSaves("A.gba");
  await settle();

  assert.equal(app.idb.get("stateauto:A.gba"), undefined,
    'otherwise "Save reset — starting fresh" is followed by an offer to un-reset it');
  assert.ok(app.idb.get("rom:A.gba"), "the ROM stays — Reset is not a delete");
  assert.ok(app.idb.get("cheats:A.gba"), "and so do the cheats");
  assert.ok(app.idb.get("frame:A.gba"), "and the picture: Reset is about progress");
  for (const k of saveKeys("A.gba")) {
    assert.equal(app.idb.get(k), undefined, k + " is save data and should be gone");
  }
});
