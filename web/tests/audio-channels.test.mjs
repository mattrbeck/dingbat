// Settings › Audio › Channels: per-channel mutes, with or without a game.
// Every way in and out reaches wasm_set_channel_mutes; the top-bar reminder
// tracks them; they hold across game loads until turned back on.

import test from "node:test";
import assert from "node:assert/strict";
import { loadApp } from "./helpers.mjs";

const setup = async () => {
  const app = await loadApp();
  app.runIn(`
    var __mutes = [];
    Module._wasm_set_channel_mutes = (v) => __mutes.push(v);
  `);
  const calls = () => JSON.parse(app.runIn("JSON.stringify(__mutes)"));
  const el = (id) => app.document.getElementById(id);
  // A channel's switch: on = it plays. flip() is the user's tap.
  const toggle = (i) => el("channel-toggle-" + i);
  const flip = async (i) => {
    toggle(i).checked = !toggle(i).checked;
    await toggle(i).dispatch("change");
  };
  return { app, calls, el, toggle, flip };
};

test("each switch mutes its own channel and plays it again", async () => {
  const { calls, toggle, flip } = await setup();
  await flip(2);        // Wave
  await flip(4);        // Sample A
  await flip(2);
  assert.deepEqual(calls(), [0b000100, 0b010100, 0b010000]);
  assert.equal(toggle(4).checked, false);
  assert.equal(toggle(2).checked, true);
});

test("Turn All Channels On is there only while something is muted", async () => {
  const { calls, el, flip, toggle } = await setup();
  assert.equal(el("channels-reset").disabled, true);
  await flip(0);
  await flip(5);
  assert.equal(el("channels-reset").disabled, false);
  assert.equal(el("settings-value-channels").textContent, "2 muted");
  await el("channels-reset").dispatch("click");
  assert.deepEqual(calls(), [0b000001, 0b100001, 0]);
  assert.equal(el("channels-reset").disabled, true);
  assert.equal(el("settings-value-channels").textContent, "All on");
  assert.equal(toggle(0).checked, true);
});

test("the top-bar reminder counts what is muted and hides when nothing is", async () => {
  const { el, flip } = await setup();
  assert.equal(el("channels-indicator").hidden, true);
  await flip(0);
  await flip(1);
  assert.equal(el("channels-indicator").hidden, false);
  assert.equal(el("channels-indicator-label").textContent, "2");
  await el("channels-reset").dispatch("click");
  assert.equal(el("channels-indicator").hidden, true);
});

test("the top-bar reminder opens Settings on Channels", async () => {
  const { app, el } = await setup();
  await el("channels-indicator").dispatch("click");
  assert.equal(app.runIn(`settingsModal.classList.contains("open")`), true);
  assert.equal(app.runIn("settingsPane"), "channels");
});

test("with no game loaded every channel can be muted", async () => {
  const { app, calls, toggle, flip } = await setup();
  assert.equal(app.api.currentRomName ?? "", "");
  for (const i of [0, 5]) await flip(i);
  assert.deepEqual(calls(), [0b000001, 0b100001]);
  assert.equal(toggle(5).checked, false);
});

test("mutes set before or between games hold across a load", async () => {
  const { app, calls, toggle, flip, el } = await setup();
  app.runIn(`Module.ccall = () => 0;`);
  await flip(3);
  await app.runIn(`loadRom("B.gba", "B.gba")`);
  assert.equal(app.api.currentOriginalName, "B.gba");
  assert.deepEqual(calls(), [0b1000], "nothing turned the mute back off");
  assert.equal(toggle(3).checked, false);
  assert.equal(el("channels-indicator").hidden, false);
});
