// The app's one question (index.js askConfirm), which every confirm() became.

import test from "node:test";
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { loadApp, settle } from "./helpers.mjs";

test("the app opens no native dialog", () => {
  for (const f of ["../index.js", "../netplay.js", "../settings.js"]) {
    const src = readFileSync(new URL(f, import.meta.url), "utf8");
    assert.equal(src.match(/(^|[^a-zA-Z_.])(alert|confirm)\(/g), null, f);
  }
});

test("a destroying answer is red and focus starts on Cancel; a plain one is the primary", async () => {
  const app = await loadApp();
  const el = (id) => app.document.getElementById(id);
  const focused = [];
  for (const id of ["confirm-ok", "confirm-cancel"]) el(id).focus = () => focused.push(id);
  app.state.confirmResult = false;
  app.runIn(`askConfirm({ title: "Delete?", text: "Gone.", ok: "Delete", danger: true })`);
  assert.equal(el("confirm-ok").className, "button button-destroy");
  assert.equal(focused.at(-1), "confirm-cancel");
  await settle();
  app.runIn(`askConfirm({ title: "Update now?", text: "Reloads.", ok: "Update" })`);
  assert.equal(el("confirm-ok").className, "button button-primary");
  assert.equal(focused.at(-1), "confirm-ok");
  assert.equal(el("confirm-note").hidden, true);
});

test("over another modal: Escape answers the question only, and the modal gets its trap back", async () => {
  const app = await loadApp();
  // Leave the question open: this test answers it itself.
  const modal = app.document.getElementById("confirm-modal");
  delete modal.classList.add;
  app.runIn(`openSettingsModal()`);
  let answer;
  app.runIn(`askConfirm({ title: "Reset all settings?", text: "", ok: "Reset", danger: true })`)
    .then((a) => { answer = a; });
  assert.ok(modal.classList.contains("open"));
  assert.equal(app.runIn("padContext()"), "modal");
  await app.dispatchDoc("keydown", { key: "Escape" });
  await settle();
  assert.equal(answer, false);
  assert.ok(!modal.classList.contains("open"));
  assert.ok(app.document.getElementById("settings-modal").classList.contains("open"), "Settings stays");
  assert.equal(app.runIn("modalTrapOverlay === settingsModal"), true);
});

// Modals.bug_confirm_hands_trap_to_removed_overlay: a sync overlay (here
// "Games removed on another device") dismissed under the question, which then
// hands the trap back only to a modal still open.
test("answering the question does not hand the trap to a modal that closed under it", async () => {
  const app = await loadApp({ confirmResult: null });
  // A sync reaches the deleted-games prompt.
  app.runIn("globalThis.__tomb = confirmTombstones(['Gone.gba'])");
  await settle();
  const tombOverlay = app.runIn("modalTrapOverlay");
  assert.ok(tombOverlay && tombOverlay.classList.contains("sync-modal"));
  // A question opens over it (the online link's "Different game files").
  app.runIn("globalThis.__q = askConfirm({ title: 'Different game files', text: '', ok: 'Continue', cancel: 'Leave' })");
  await settle();
  assert.equal(app.runIn("modalTrapOverlay === confirmModal"), true);
  // Escape: the prompt's capture listener dismisses it ("continue"), and
  // stops the event before the handler that would answer the question.
  const closeBtn = tombOverlay.children[0].children[0];
  closeBtn.dispatch("click");
  await settle();
  assert.equal(await app.runIn("globalThis.__tomb"), "continue");
  // The question is answered.
  app.document.getElementById("confirm-ok").dispatch("click");
  await settle();
  assert.equal(await app.runIn("globalThis.__q"), true);
  assert.notEqual(app.runIn("modalTrapOverlay"), tombOverlay,
                  "the trap went back to the removed deleted-games prompt");
});

test("Delete in Save States asks, and a No deletes nothing", async () => {
  const app = await loadApp({ confirmResult: false });
  app.api.currentOriginalName = "G.gba";
  await app.api.dbPut("state:G.gba:2", new Uint8Array(4));
  app.runIn("slotHasState[2] = true; selectedSlot = 2;");
  await app.document.getElementById("states-delete").dispatch("click");
  await settle();
  assert.deepEqual(app.confirms, ["Delete the state in slot 3? This can't be undone."]);
  assert.ok(app.idb.get("state:G.gba:2"), "kept");
});
