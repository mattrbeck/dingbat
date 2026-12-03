// Several files picked or dropped at once (index.js addGameFiles): every
// game goes into the library and none is opened, a save rides in with the
// game it is named for, no question is asked on the way, and what stayed
// out is listed with its reason.

import test from "node:test";
import assert from "node:assert/strict";
import { loadApp, u8, eq, settle, fakeFile } from "./helpers.mjs";

const gba = (n) => u8(0, 0, 0, 0xea, n); // an ARM branch at the entry passes the file check
const names = (app) => app.idb.get("recent").map((r) => r.name).sort();
const rows = (app) => app.document.getElementById("not-added-list").children
  .map((li) => [li.children[0].children[0].textContent, li.children[0].children[1].textContent,
                li.children.length > 1]);
const drop = async (app, files) => {
  await app.dispatchDoc("drop", { dataTransfer: { files } });
  for (let i = 0; i < 6; i++) await settle();
};

test("several games dropped: all in the library, none opened, one closing toast", async () => {
  const app = await loadApp();
  await drop(app, [fakeFile("A.gba", gba(1)), fakeFile("B.gba", gba(2)), fakeFile("C.gba", gba(3))]);
  eq(names(app), ["A.gba", "B.gba", "C.gba"]);
  assert.equal(app.api.currentRomName, null, "nothing booted");
  assert.ok(app.toasts.includes("3 games added"));
  assert.ok(!app.document.getElementById("not-added-modal").classList.contains("open"));
  eq(app.confirms, []);
});

test("one file is opened as ever", async () => {
  const app = await loadApp();
  app.runIn("Module.ccall = () => {}");
  await drop(app, [fakeFile("A.gba", gba(1))]);
  eq(names(app), ["A.gba"]);
  assert.ok(!app.toasts.some((t) => /added/.test(t)));
});

test("a save goes in with the game of its name, only where the game has none", async () => {
  const app = await loadApp();
  await app.api.addRecentRom("Old.gba", gba(9));
  await app.api.dbPut("save:Old.gba", u8(7, 7));
  await drop(app, [
    fakeFile("New.gba", gba(1)), fakeFile("New.sav", u8(1, 2, 3)),
    fakeFile("Old.gba", gba(9)), fakeFile("Old.sav", u8(4)),
    fakeFile("Nobody.sav", u8(5)),
  ]);
  eq(app.idb.get("save:New.gba"), u8(1, 2, 3));
  eq(app.idb.get("save:Old.gba"), u8(7, 7), "a save already there is not replaced");
  assert.equal(app.idb.get("save:Nobody.gba"), undefined);
  assert.ok(app.document.getElementById("not-added-modal").classList.contains("open"));
  assert.equal(app.document.getElementById("not-added-title").textContent, "2 files not added");
  assert.equal(app.document.getElementById("not-added-text").textContent, "2 games were added, 1 with its save.");
  eq(rows(app), [["Old.sav", "This game already has a save", false],
                 ["Nobody.sav", "No game with this name", false]]);
});

test("a game and its save alone: added, not opened", async () => {
  const app = await loadApp();
  await drop(app, [fakeFile("Solo.gba", gba(1)), fakeFile("Solo.sav", u8(1))]);
  eq(names(app), ["Solo.gba"]);
  assert.equal(app.api.currentRomName, null);
  assert.ok(app.toasts.includes("1 game added with its save"));
});

test("a name that is another game's is held back, and Review asks the usual question", async () => {
  const app = await loadApp();
  await app.api.addRecentRom("Same.gba", gba(1));
  await drop(app, [fakeFile("Same.gba", gba(2)), fakeFile("Other.gba", gba(3)), fakeFile("notes.txt", u8(1))]);
  eq(app.idb.get("rom:Same.gba").data, gba(1), "not replaced unasked");
  eq(names(app), ["Other.gba", "Same.gba"]);
  assert.ok(!app.document.getElementById("rom-clash-modal").classList.contains("open"), "no question mid-batch");
  eq(rows(app), [["Same.gba", "A different game with this name is here", true],
                 ["notes.txt", "Not a game file", false]]);

  const review = app.document.getElementById("not-added-list").children[0].children[1];
  review.dispatch("click");
  for (let i = 0; i < 4; i++) await settle();
  assert.ok(app.document.getElementById("rom-clash-modal").classList.contains("open"));
  await app.document.getElementById("rom-clash-both").dispatch("click");
  for (let i = 0; i < 6; i++) await settle();
  eq(names(app), ["Other.gba", "Same (2).gba", "Same.gba"]);
  eq(rows(app), [["notes.txt", "Not a game file", false]]);
  assert.equal(app.document.getElementById("not-added-text").textContent, "2 games were added.");
  assert.equal(app.runIn("modalTrapOverlay === notAddedModal"), true, "the list has the focus trap again");
});

test("a file that fails the file check waits behind Review; the last row leaving closes the list", async () => {
  const app = await loadApp();
  await drop(app, [fakeFile("Good.gba", gba(1)), fakeFile("Odd.gba", u8(1, 2, 3, 4))]);
  eq(names(app), ["Good.gba"]);
  eq(rows(app), [["Odd.gba", "File check failed", true]]);
  app.document.getElementById("not-added-list").children[0].children[1].dispatch("click");
  for (let i = 0; i < 4; i++) await settle();
  assert.ok(app.document.getElementById("rom-warn-modal").classList.contains("open"));
  await app.document.getElementById("rom-warn-load").dispatch("click");
  for (let i = 0; i < 6; i++) await settle();
  eq(names(app), ["Good.gba", "Odd.gba"]);
  assert.ok(!app.document.getElementById("not-added-modal").classList.contains("open"));
  assert.ok(app.toasts.includes("2 games added"));
});

test("a save waiting for a held-back game goes in once Review adds the game", async () => {
  const app = await loadApp();
  await drop(app, [fakeFile("Good.gba", gba(1)), fakeFile("Odd.gba", u8(1, 2, 3, 4)),
                   fakeFile("odd.sav", u8(8, 9)), fakeFile("Nobody.sav", u8(5))]);
  eq(rows(app), [["Odd.gba", "File check failed", true],
                 ["odd.sav", "No game with this name", false],
                 ["Nobody.sav", "No game with this name", false]]);
  app.document.getElementById("not-added-list").children[0].children[1].dispatch("click");
  for (let i = 0; i < 4; i++) await settle();
  await app.document.getElementById("rom-warn-load").dispatch("click");
  for (let i = 0; i < 6; i++) await settle();
  eq(app.idb.get("save:Odd.gba"), u8(8, 9));
  eq(rows(app), [["Nobody.sav", "No game with this name", false]]);
  assert.equal(app.document.getElementById("not-added-text").textContent, "2 games were added, 1 with its save.");
});

test("the picker takes several files too", async () => {
  const app = await loadApp();
  const made = [];
  const create = app.document.createElement.bind(app.document);
  app.document.createElement = (tag) => { made.push(create(tag)); return made.at(-1); };
  await app.document.getElementById("lib-add").dispatch("click");
  const input = made.find((e) => e.tagName === "INPUT");
  assert.equal(input.multiple, true);
  input.files = [fakeFile("A.gba", gba(1)), fakeFile("B.gb", u8(1))];
  await input.dispatch("input");
  for (let i = 0; i < 6; i++) await settle();
  eq(names(app), ["A.gba"]);
  eq(rows(app), [["B.gb", "File check failed", true]]);
});
