// The log: lines kept whether or not it is open, repeats counted on one
// line, what Copy writes, where the panel docks, and what Escape closes.

import test from "node:test";
import assert from "node:assert/strict";
import { loadApp } from "./helpers.mjs";

const lines = (app) => JSON.parse(app.runIn("JSON.stringify(logLines.map((l) => [l.level, l.text, l.n]))"));

test("a line that repeats the one above is counted on it; another level or text is not", async () => {
  const app = await loadApp();
  app.runIn(`logLines = []; log("heap 17MB"); log("heap 17MB"); log("heap 17MB", "warn"); log("x"); log("heap 17MB")`);
  assert.deepEqual(lines(app), [["info", "heap 17MB", 2], ["warn", "heap 17MB", 1], ["info", "x", 1], ["info", "heap 17MB", 1]]);
});

test("it keeps the newest lines, up to its limit", async () => {
  const app = await loadApp();
  app.runIn(`logLines = []; for (let i = 0; i < LOG_MAX_ENTRIES + 5; i++) log("line " + i)`);
  const kept = lines(app);
  assert.equal(kept.length, app.runIn("LOG_MAX_ENTRIES"));
  assert.equal(kept[0][1], "line 5");
});

test("no rows are drawn while it is closed; opening draws them, closing drops them", async () => {
  const app = await loadApp();
  const rows = () => app.document.getElementById("log-entries").children.length;
  app.runIn(`logLines = []; log("a"); log("b", "error")`);
  assert.equal(rows(), 0);
  await app.runIn("openLog()");
  assert.equal(app.document.getElementById("log").hidden, false);
  assert.equal(rows(), 2);
  app.runIn(`log("c")`);
  assert.equal(rows(), 3);
  assert.equal(app.document.getElementById("log-error-count").textContent, "1");
  app.runIn("closeLog()");
  await new Promise((r) => setTimeout(r, app.runIn("MOTION.base") + 40));   // it slides away first
  assert.equal(app.document.getElementById("log").hidden, true);
  assert.equal(app.runIn("logLines.every((l) => l.el === null)"), true);
});

test("Escape closes it only once nothing else is open", async () => {
  const app = await loadApp();
  const esc = () => app.dispatchDoc("keydown", { key: "Escape", code: "Escape", target: app.document.body });
  app.document.getElementById("menu-dropdown").hidden = false;
  await app.runIn("openLog()");
  await esc();
  assert.equal(app.runIn("logOpen"), true, "the menu took that one");
  await esc();
  assert.equal(app.runIn("logOpen"), false);
});

test("it docks where there is room: a choice on a wide window, none on a narrow or short one", async () => {
  const app = await loadApp();
  const place = (w, h) => JSON.parse(app.runIn(
    `window.innerWidth = ${w}; window.innerHeight = ${h}; JSON.stringify(logPlace())`));
  assert.deepEqual(place(1440, 900), { mode: "side", fixed: false });
  app.runIn(`logPrefs.dock = "bottom"`);
  assert.deepEqual(place(1440, 900), { mode: "bottom", fixed: false });
  assert.deepEqual(place(390, 844), { mode: "bottom", fixed: true });
  assert.deepEqual(place(844, 390), { mode: "side", fixed: true });
});
