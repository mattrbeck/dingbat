// Settings is a map of typed rows drawn by one renderer (web/settings.js,
// docs/dev/settings-design.md). The map: its panes, and the rule its words
// follow. The renderer: one real control a row, under the id index.js binds.
// The address: each pane has a URL, and the dialog follows history.

import test from "node:test";
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import vm from "node:vm";
import { loadApp, settle } from "./helpers.mjs";

// --- A document that keeps what it is given ----------------------------------

class El {
  constructor(tag) {
    this.tag = tag;
    this.children = [];
    this.attrs = {};
    this.dataset = {};
    this.className = "";
    this.style = { props: {}, setProperty(k, v) { this.props[k] = v; } };
    this.listeners = {};
    const el = this;
    this.classList = { add(c) { el.className = (el.className + " " + c).trim(); } };
  }
  append(...cs) { this.children.push(...cs); }
  setAttribute(k, v) { this.attrs[k] = String(v); }
  addEventListener(t, f) { (this.listeners[t] ??= []).push(f); }
  set innerHTML(v) { this.html = v; }
  all(pred, out = []) {
    for (const c of this.children) {
      if (!(c instanceof El)) continue;
      if (pred(c)) out.push(c);
      c.all(pred, out);
    }
    return out;
  }
  is(cls) { return this.className.split(/\s+/).includes(cls); }
}
const doc = { createElement: (tag) => new El(tag) };

const ctx = vm.createContext({});
vm.runInContext(readFileSync(new URL("../settings.js", import.meta.url), "utf8"), ctx);
const SettingsMap = vm.runInContext("SettingsMap", ctx);
// Through JSON: the map's arrays are another realm's.
const plain = (v) => JSON.parse(JSON.stringify(v ?? null));
const eq = (a, b, msg) => assert.deepEqual(plain(a), plain(b), msg);

const rendered = () => {
  const nav = new El("div"), panes = new El("div");
  SettingsMap.render(doc, nav, panes);
  return { nav, panes };
};
const rowsOf = (p) => p.sections.flatMap((s) => s.rows);

// --- The map -----------------------------------------------------------------

test("the panes are the spec's, in the root list's order", () => {
  eq(SettingsMap.TOP, [["appearance", "controls", "audio"], ["play", "gb", "gba", "ds"], ["drive", "general"]]);
  eq(SettingsMap.TOP_IDS.map((id) => SettingsMap.pane(id).title),
     ["Display & Appearance", "Controls", "Audio", "Play", "Game Boy", "Game Boy Advance",
      "Nintendo DS", "Google Drive", "General"]);
  const subs = SettingsMap.PANES.filter((p) => p.parent).map((p) => [p.id, p.parent]);
  eq(subs, [["controller", "controls"], ["keyboard", "controls"], ["channels", "audio"], ["webhook", "general"], ["privacy", "general"]]);
  const ids = SettingsMap.PANES.map((p) => p.id);
  assert.equal(new Set(ids).size, ids.length, "one pane an id");
});

test("each section's rows are where the spec puts them", () => {
  const sections = (id) => SettingsMap.pane(id).sections.map((s) => [s.header || "", s.rows.map((r) => r.label || r.kind)]);
  eq(sections("play"), [
    ["Opening a game", ["Where you left off", "From the game’s save"]],
    ["", ["Rewind", "Run-ahead"]],
  ]);
  eq(sections("audio"), [
    ["Playback", ["Pitch-correct fast-forward", "Play in Silent Mode"]],
    ["Game Boy Advance sound", ["Interpolation", "Analog filter", "Enhanced music synthesis"]],
    ["", ["Channels"]],
  ]);
  eq(sections("appearance"), [
    ["Theme", ["themeGallery"]],
    ["Game screen", ["Color correction", "Filter", "Integer scaling", "Reproduce motion blur", "Ambient glow"]],
  ]);
  eq(sections("gba"), [
    ["BIOS", ["GBA BIOS", "Play BIOS intro"]],
    ["BIOS calls", ["Built-in", "Your BIOS", "Your BIOS for startup only"]],
  ]);
  eq(sections("general").map((s) => s[0]), ["Advanced", "About", ""]);
  eq(sections("general")[1][1], ["Version", "Privacy", "Acknowledgements", "Source"]);
  assert.ok(!rowsOf(SettingsMap.pane("controls")).some((r) => r.label === "Run-ahead"), "Run-ahead is Play's");
});

test("every row that leads somewhere leads to a pane", () => {
  for (const p of SettingsMap.PANES) {
    if (p.parent) assert.ok(SettingsMap.pane(p.parent), p.id + "'s parent");
    for (const r of rowsOf(p)) {
      if (r.kind !== "nav") continue;
      if (r.to) assert.equal(SettingsMap.parent(r.to), p.id, `${r.label} opens a sub-pane of ${p.id}`);
      else assert.ok(r.href, r.label + " is a link");
    }
  }
});

test("the words are terse: no footers, no descriptions, no locks", () => {
  for (const p of SettingsMap.PANES) {
    for (const s of p.sections) {
      assert.equal(s.footer, undefined, `${p.id} / ${s.header}: a footer only when it changes a choice`);
      for (const r of s.rows) {
        assert.equal(r.sub, undefined, `${r.label}: a name explains itself`);
        assert.equal(r.locked, undefined, `${r.label}: the web is free`);
        if (r.label) assert.ok(r.label.length <= 30, `"${r.label}" is a name, not a sentence`);
      }
    }
  }
  const src = readFileSync(new URL("../settings.js", import.meta.url), "utf8");
  for (const old of ["LCD response", "(SWI)", "HLE", "Supporter"]) {
    assert.ok(!src.includes(old), `"${old}" is not a word Settings uses`);
  }
});

test("a choice is segmented at 2 to 4 short options and a menu past that", () => {
  for (const p of SettingsMap.PANES) {
    for (const r of rowsOf(p)) {
      if (r.kind === "segmented") {
        assert.ok(r.options.length >= 2 && r.options.length <= 4, r.label);
        for (const [, label] of r.options) assert.ok(label.length <= 10, `${r.label}: "${label}" fits a segment`);
      }
      if (r.kind === "menu") {
        assert.ok(r.options.length >= 5 || r.options.some(([, label]) => label.length > 10),
          `${r.label}: a menu is for 5+ options or long names`);
      }
    }
  }
});

// --- The renderer ------------------------------------------------------------

test("the privacy policy is drawn whole from privacy.md", () => {
  const md = readFileSync(new URL("../privacy.md", import.meta.url), "utf8");
  const parts = SettingsMap.prose(doc, md);
  const text = (e) => (e instanceof El ? (e.textContent ?? "") + e.children.map(text).join("") : e);
  assert.equal(parts.length, md.match(/^## /gm).length + 1, "the opening, then a section a heading");
  const flat = (s) => s.replace(/\s+/g, "");
  assert.equal(flat(parts.map(text).join("")),
    flat(md.replace(/^# .*\n/, "").replace(/^(## |- )/gm, "").replace(/\]\(https:[^)]+\)|\[|\*\*|`/g, "")));
  const links = parts.flatMap((p) => p.all((e) => e.tag === "a"));
  assert.ok(links.length && links.every((a) => a.href.startsWith("https://") && a.rel === "noopener"));
});

test("privacy.html is privacy.md as a page", async () => {
  const { render } = await import("../../tools/privacy-page.mjs");
  const md = readFileSync(new URL("../privacy.md", import.meta.url), "utf8");
  assert.equal(readFileSync(new URL("../privacy.html", import.meta.url), "utf8"), render(md),
    "run node tools/privacy-page.mjs");
});

test("each typed row is one real control, under the id index.js binds", () => {
  const { panes } = rendered();
  const byId = (id) => panes.all((e) => e.id === id)[0];

  const sw = byId("rewind-toggle");
  eq([sw.tag, sw.type, sw.attrs.role, sw.checked], ["input", "checkbox", "switch", true]);

  const seg = byId("runahead-picker");
  assert.equal(seg.attrs.role, "radiogroup");
  assert.equal(seg.attrs["aria-labelledby"], "runahead-picker-label");
  const opts = seg.all((e) => e.tag === "input");
  eq(opts.map((o) => [o.type, o.name, o.value, o.dataset.value, o.checked, o.attrs["aria-label"] ?? null]),
     [["radio", "runahead-picker", "0", "0", true, null], ["radio", "runahead-picker", "1", "1", false, "1 frame"],
      ["radio", "runahead-picker", "2", "2", false, "2 frames"], ["radio", "runahead-picker", "3", "3", false, "3 frames"]]);

  const menu = byId("upscale-filter-select");
  assert.equal(menu.tag, "select");
  eq(menu.children.map((o) => [o.value, o.textContent]),
     [["none", "None"], ["grid", "LCD grid"], ["rgb", "RGB subpixels"], ["hq4x", "hq4x"], ["xbr", "xBR"]]);

  // A check list: radios of one name in the group, each with its tick's slot.
  const modes = byId("gba-bios-mode-group");
  assert.equal(modes.attrs.role, "radiogroup");
  const radios = modes.all((e) => e.tag === "input");
  eq(radios.map((r) => [r.type, r.name, r.value, r.checked]),
     [["radio", "gba-bios-mode", "0", true], ["radio", "gba-bios-mode", "1", false], ["radio", "gba-bios-mode", "2", false]]);
  for (const row of modes.children) assert.equal(row.all((e) => e.is("s-slot")).length, 1, "the trailing slot is reserved");

  // A file: its value reads None, with Choose and a Remove that is off.
  eq([byId("gba-bios-status").textContent, byId("pick-gba-bios").tag, byId("remove-gba-bios").disabled],
     ["None", "button", true]);

  const reset = byId("reset-settings");
  assert.equal(reset.tag, "button");
  assert.ok(reset.is("s-danger"), "a destructive action is marked");

  const kbd = panes.all((e) => e.tag === "kbd" && e.textContent === "Shift+Tab")[0];
  assert.ok(kbd, "an info row's key is a keycap");

  const nav = panes.all((e) => e.tag === "a" && e.dataset.pane === "channels")[0];
  assert.equal(nav.href, "#settings/channels", "a nav row is a link to its pane's URL");
});

test("every control index.js binds is drawn, once", () => {
  const { nav, panes } = rendered();
  const ids = [...nav.all((e) => !!e.id), ...panes.all((e) => !!e.id)].map((e) => e.id);
  const seen = new Set();
  for (const id of ids) {
    assert.ok(!seen.has(id), "#" + id + " is drawn twice");
    seen.add(id);
  }
  // The ids the rest of index.js looks up: each is a setting (or its row)
  // that Settings had before the map.
  const bound = [
    "color-correct-toggle", "upscale-filter-select", "integer-scale-toggle", "lcd-response-toggle",
    "ambient-glow-toggle", "theme-picker",
    "large-controls-toggle", "control-style-picker", "joystick-mode-picker", "joystick-mode-row",
    "landscape-buttons-picker", "hide-touch-on-gamepad-toggle", "gb-rumble-toggle", "input-display-toggle",
    "kb-preset-picker", "kb-bindings",
    "pitch-correct-ff-toggle", "play-in-silent-toggle", "play-in-silent-row", "fifo-interp-toggle",
    "audio-lowpass-toggle", "mp2k-hle-toggle",
    "channel-toggle-0", "channel-toggle-1", "channel-toggle-2", "channel-toggle-3", "channel-toggle-4",
    "channel-toggle-5", "channels-reset",
    "library-open-picker", "rewind-toggle", "runahead-picker",
    "gb-palette-picker", "gb-palette-custom-row", "gb-palette-shade-0", "gb-palette-shade-3", "gb-palette-reset",
    "sgb-toggle", "sgb-border-toggle", "sgb-border-row", "gbc-bootrom-status", "pick-gbc-bootrom", "remove-gbc-bootrom",
    "gba-bios-status", "pick-gba-bios", "remove-gba-bios", "gba-run-bios-toggle", "gba-run-bios-row", "gba-bios-mode-group",
    "nds-layout-select", "nds-gpu-status", "nds-bios9-status", "pick-nds-bios9", "remove-nds-bios9",
    "pick-nds-bios7", "pick-nds-firmware", "nds-user",
    "gdrive-body", "save-hook-url", "save-hook-status", "ds-beta-toggle", "force-update", "show-log",
    "settings-version-row", "reset-settings",
  ];
  for (const id of bound) assert.ok(seen.has(id), "#" + id + " is missing from Settings");
  // The DS display choices are bound by name, as the Screens panel's are.
  const named = (attr) => panes.all((e) => attr in e.attrs).map((e) => [e.tag, e.attrs[attr]]);
  eq(named("data-nds-select"), [["select", "layout"], ["select", "gap"], ["select", "rot"], ["select", "gpu"]]);
  eq(named("data-nds-toggle"), [["input", "swap"], ["input", "barHide"]]);
  eq(named("data-nds-chips"), [["div", "hd"]]);
});

test("the root list links every top pane, and a sub-pane links back up", () => {
  const { nav, panes } = rendered();
  const links = nav.all((e) => e.tag === "a");
  eq(links.map((a) => a.href), SettingsMap.TOP_IDS.map((id) => "#settings/" + id));
  const ds = links.find((a) => a.dataset.pane === "ds");
  assert.ok(ds.is("ds-beta-only"), "Nintendo DS shows only with DS beta on");
  const badge = ds.all((e) => e.is("s-badge"))[0];
  eq([badge.textContent, badge.dataset.short], ["Experimental", "Exp."]);

  const boxes = panes.children;
  eq(boxes.map((b) => b.id), SettingsMap.PANES.map((p) => "settings-pane-" + p.id));
  assert.ok(boxes.every((b) => b.hidden === true), "a pane shows when it is opened");
  const up = (id) => boxes.find((b) => b.dataset.pane === id).all((e) => e.is("s-up"))[0];
  assert.equal(up("channels").href, "#settings/audio");
  assert.equal(up("audio"), undefined);
});

test("a row's condition is a class the page's state answers", () => {
  const { panes } = rendered();
  const row = (id) => panes.all((e) => e.all((c) => c.id === id).length > 0 && e.is("s-row"))[0];
  assert.ok(row("nds-bar-hide-toggle").is("nds-phone-only"));
  const touch = panes.all((e) => e.is("s-section") && e.is("s-when-touch"));
  assert.equal(touch.length, 1, "the Touch section is a touch screen's");
  const keys = panes.all((e) => e.tag === "a" && e.dataset.pane === "keyboard" && e.is("s-nav"))[0];
  assert.ok(keys.is("s-when-keys"), "Keyboard shows where there is one");
  assert.equal(panes.all((e) => e.id === "joystick-mode-row")[0].hidden, true, "Joystick appears with its choice");
});

// --- The address -------------------------------------------------------------

test("a pane's URL and back again", () => {
  assert.equal(SettingsMap.url(null), "#settings");
  assert.equal(SettingsMap.url("audio"), "#settings/audio");
  eq(SettingsMap.route("#settings"), { pane: null });
  eq(SettingsMap.route("#settings/audio"), { pane: "audio" });
  eq(SettingsMap.route("#settings/channels"), { pane: "channels" });
  eq(SettingsMap.route("#settings/video"), { pane: "appearance" }, "the old section name still lands");
  eq(SettingsMap.route("#settings/nope"), { pane: null }, "an unknown pane is Settings itself");
  assert.equal(SettingsMap.route(""), null);
  assert.equal(SettingsMap.route("#other"), null);
  assert.equal(SettingsMap.route("#settings-x"), null);
  for (const p of SettingsMap.PANES) eq(SettingsMap.route(SettingsMap.url(p.id)), { pane: p.id });
});

const withHistory = async (o = {}) => {
  const app = await loadApp({ history: true, ...o });
  const at = () => [app.sandbox.location.hash, app.hist.i];
  const pane = () => app.runIn("settingsPane");
  const open = () => app.runIn(`settingsModal.classList.contains("open")`);
  return { app, at, pane, open };
};

test("the dialog: opening is one entry, the sidebar replaces it, a sub-pane adds one", async () => {
  const { app, at, pane, open } = await withHistory();
  app.runIn("openSettingsModal()");
  eq([pane(), at()], ["appearance", ["#settings/appearance", 1]]);
  app.runIn(`settingsGo("audio")`);
  eq([pane(), at()], ["audio", ["#settings/audio", 1]], "across the sidebar: the same entry");
  app.runIn(`settingsGo("channels")`);
  eq([pane(), at()], ["channels", ["#settings/channels", 2]]);
  // Its way back up is the browser's Back.
  app.runIn(`settingsGo("audio")`);
  await settle();
  eq([pane(), at()], ["audio", ["#settings/audio", 1]]);
  app.runIn("closeSettingsModal()");
  await settle();
  eq([open(), at()], [false, ["", 0]], "closing gives the address back");
  assert.equal(app.lsMap.get("settings-section"), "audio", "the pane last shown is remembered");
});

test("a phone: the list, a pane and a sub-pane are a level each, and Back steps out", async () => {
  const { app, at, pane, open } = await withHistory();
  app.state.mediaMatches["(max-width: 759px)"] = true;
  app.runIn("openSettingsModal()");
  eq([pane(), at()], [null, ["#settings", 1]], "a phone opens on the list");
  assert.equal(app.document.getElementById("settings-frame").dataset.screen, "root");
  app.runIn(`settingsGo("controls")`);
  app.runIn(`settingsGo("keyboard")`);
  eq([pane(), at()], ["keyboard", ["#settings/keyboard", 3]]);
  assert.equal(app.document.getElementById("settings-back-label").textContent, "Controls");
  assert.equal(app.document.getElementById("settings-bar-pane").textContent, "Keyboard");
  for (const want of [["controls", ["#settings/controls", 2]], [null, ["#settings", 1]]]) {
    app.sandbox.history.back();
    await settle();
    eq([pane(), at()], want);
  }
  assert.equal(open(), true);
  app.sandbox.history.back();
  await settle();
  eq([open(), at()], [false, ["", 0]], "Back from the list closes Settings");
  // Forward again: the address names Settings, so it opens.
  app.sandbox.history.forward();
  await settle();
  eq([open(), pane(), at()], [true, null, ["#settings", 1]]);
  app.runIn("closeSettingsModal()");
  await settle();
  eq([open(), at()], [false, ["", 0]]);
});

test("an address that names a pane opens it as the gear would, an entry a level", async () => {
  const { app, at, pane, open } = await withHistory();
  // As the page loads on the link: its entry becomes the page's own.
  app.sandbox.history.replaceState(null, "", "/#settings/channels");
  app.runIn("settingsRouteNow()");
  eq([open(), pane(), at()], [true, "channels", ["#settings/channels", 2]]);
  eq(app.hist.entries.map((e) => e.url), ["/", "#settings/audio", "#settings/channels"]);
  // Its way back up, then out: nothing of the link is left in the address.
  app.runIn(`settingsGo("audio")`);
  await settle();
  eq([pane(), at()], ["audio", ["#settings/audio", 1]]);
  app.runIn("closeSettingsModal()");
  await settle();
  eq([open(), at()], [false, ["", 0]]);
});

test("a phone on a pane's address has the list beneath it", async () => {
  const { app, at, pane, open } = await withHistory();
  app.state.mediaMatches["(max-width: 759px)"] = true;
  app.sandbox.history.replaceState(null, "", "/#settings/gb");
  app.runIn("settingsRouteNow()");
  eq([pane(), at()], ["gb", ["#settings/gb", 2]]);
  app.sandbox.history.back();
  await settle();
  eq([open(), pane(), at()], [true, null, ["#settings", 1]]);
  app.sandbox.history.back();
  await settle();
  eq([open(), at()], [false, ["", 0]]);
});

test("a reload on an entry of ours keeps the entries beneath it", async () => {
  const { app, at, pane, open } = await withHistory();
  // What a reload leaves: the stack, and the state of the entry showing.
  app.sandbox.history.pushState({ dingbatSettings: 1 }, "", "#settings/audio");
  app.sandbox.history.pushState({ dingbatSettings: 2 }, "", "#settings/channels");
  app.runIn("settingsRouteNow()");
  eq([open(), pane(), at()], [true, "channels", ["#settings/channels", 2]]);
  app.runIn("closeSettingsModal()");
  await settle();
  eq([open(), at()], [false, ["", 0]]);
});

test("leaving a sub-pane by the sidebar leaves no entry for it: Back closes", async () => {
  const { app, at, pane, open } = await withHistory();
  app.runIn(`openSettingsModal("audio")`);
  app.runIn(`settingsGo("channels")`);
  eq(at(), ["#settings/channels", 2]);
  app.runIn(`settingsGo("play")`);
  await settle();
  eq([pane(), at()], ["play", ["#settings/play", 1]], "the sub-pane's entry is the one given up");
  app.sandbox.history.back();
  await settle();
  eq([open(), at()], [false, ["", 0]]);
});

test("a pane come back to from its sub-pane is where it was; a fresh open is at the top", async () => {
  const app = await loadApp();
  const scroll = app.document.getElementById("settings-scroll");
  app.runIn(`openSettingsModal("controls")`);
  scroll.scrollTop = 180;
  app.runIn(`settingsGo("controller")`);
  assert.equal(scroll.scrollTop, 0, "a pane opens at its top");
  assert.equal(app.document.getElementById("settings-frame").dataset.move, "down");
  app.runIn(`settingsGo("controls")`);
  assert.equal(scroll.scrollTop, 180);
  assert.equal(app.document.getElementById("settings-frame").dataset.move, "up");
  scroll.scrollTop = 90;
  app.runIn("closeSettingsModal()");
  app.runIn("openSettingsModal()");
  assert.equal(scroll.scrollTop, 0);
  assert.equal(app.document.getElementById("settings-frame").dataset.move, "across", "opening does not slide");
});

test("the Close under a double-tap on the gear does not close", async () => {
  const app = await loadApp();
  const close = app.document.getElementById("settings-close");
  const open = () => app.runIn(`settingsModal.classList.contains("open")`);
  app.runIn("openSettingsModal()");
  await close.dispatch("click");
  assert.equal(open(), true, "the tap that follows the open at once is the gear's second");
  app.runIn("settingsShownAt = performance.now() - 300");
  await close.dispatch("click");
  assert.equal(open(), true, "nor one just after its first frame");
  app.runIn("settingsShownAt = performance.now() - 1000");
  await close.dispatch("click");
  assert.equal(open(), false);
});

test("a key row stops waiting when focus moves on, and an unbound key reads None", async () => {
  const app = await loadApp();
  app.runIn("openSettingsModal('keyboard')");
  const cap = (i) => app.runIn(`kbBindingsDiv.children[${i}].children[1].textContent`);
  await app.runIn("kbBindingsDiv.children[1]").dispatch("click");
  assert.equal(cap(1), "Press a key");
  app.runIn(`kbKeyHandler({ code: "Tab", preventDefault() {}, stopImmediatePropagation() {} })`);
  assert.equal(app.runIn("kbSelection"), -1);
  assert.notEqual(cap(1), "Press a key");
  // Up takes A's key: A is left with none.
  await app.runIn("kbBindingsDiv.children[0]").dispatch("click");
  app.runIn(`kbKeyHandler({ code: "KeyZ", preventDefault() {}, stopImmediatePropagation() {} })`);
  eq([cap(0), cap(4)], ["Z", "None"]);
});

test("the Nintendo DS pane is there only with DS beta on", async () => {
  const { app, pane } = await withHistory();
  app.sandbox.history.replaceState(null, "", "/#settings/ds");
  app.runIn("settingsRouteNow()");
  assert.equal(pane(), "appearance", "off: the link opens Settings, not the pane");
  app.runIn("closeSettingsModal()");
  await settle();
  app.runIn("setDsBeta(true)");
  app.runIn(`openSettingsModal("ds")`);
  assert.equal(pane(), "ds");
});

test("the pane remembered under its old section name still opens", async () => {
  const app = await loadApp({ localStorageSeed: { "settings-section": "video" } });
  app.runIn("openSettingsModal()");
  assert.equal(app.runIn("settingsPane"), "appearance");
  const gone = await loadApp({ localStorageSeed: { "settings-section": "ds" } });
  gone.runIn("openSettingsModal()");
  assert.equal(gone.runIn("settingsPane"), "appearance", "a pane no longer on offer falls back to the first");
});

test("without a history to push to, Settings still opens, moves and closes", async () => {
  const app = await loadApp();
  app.runIn("openSettingsModal()");
  app.runIn(`settingsGo("channels")`);
  assert.equal(app.runIn("settingsPane"), "channels");
  app.runIn(`settingsGo("audio")`);
  assert.equal(app.runIn("settingsPane"), "audio");
  app.runIn("closeSettingsModal()");
  assert.equal(app.runIn(`settingsModal.classList.contains("open")`), false);
});

// --- What the map leaves to index.js ------------------------------------------

test("the gallery's themes are the app's themes", async () => {
  const app = await loadApp();
  eq(SettingsMap.THEMES.map((t) => t[0]), JSON.parse(app.runIn("JSON.stringify(THEME_NAMES)")));
  for (const [name] of SettingsMap.THEMES) {
    assert.ok(app.runIn(`!!GB_THEME_PALETTES[${JSON.stringify(name)}]`), name + " has shades for its miniature");
  }
});

test("the root rows say what their panes hold", async () => {
  const app = await loadApp();
  const value = (n) => app.document.getElementById("settings-value-" + n).textContent;
  app.runIn("openSettingsModal()");
  await settle();
  eq([value("appearance"), value("gb"), value("gba"), value("drive"), value("channels"), value("keyboard")],
     ["Night", "Default", "No BIOS", "Off", "All on", "Default"]);
  app.api.setGbPaletteMode("theme");
  assert.equal(value("gb"), "App theme");
  await app.api.dbPut("bios:gba", { name: "gba_bios.bin", data: new Uint8Array(4) });
  await app.runIn("updateBiosStatusText()");
  assert.equal(value("gba"), "");
});

test("Reset All Settings asks first", async () => {
  const app = await loadApp({ confirmResult: false });
  await app.api.setRunahead(2);
  await app.document.getElementById("reset-settings").dispatch("click");
  await settle();
  assert.equal(app.confirms.length, 1);
  assert.match(app.confirms[0], /Your games and saves are kept/);
  assert.equal(app.api.runaheadFrames, 2, "declined: nothing changes");
  app.setConfirmResult(true);
  await app.document.getElementById("reset-settings").dispatch("click");
  await settle();
  assert.equal(app.api.runaheadFrames, 0);
});

test("a setting the core reads at load says so when changed mid-game", async () => {
  const app = await loadApp();
  const intro = app.document.getElementById("gba-run-bios-toggle");
  intro.checked = false;
  await intro.dispatch("change");
  assert.ok(!app.toasts.includes("Applies the next time a game is loaded"), "no game: nothing to say");
  app.runIn(`currentRomName = "A.gba"`);
  intro.checked = true;
  await intro.dispatch("change");
  assert.ok(app.toasts.includes("Applies the next time a game is loaded"));
});
