// The Game Boy shade palette: one setting with a mode (core / theme /
// custom). The substitution happens in the glpresent.js shader; with no GL
// context here, what is pinned is the decision: which four colours, and
// whether they apply at all.

import test from "node:test";
import assert from "node:assert/strict";
import { loadApp, eq, settle } from "./helpers.mjs";

// --- contrast, for the "a ramp must not collapse" test ----------------------
const relLum = (hex) => {
  const [r, g, b] = [1, 3, 5].map((i) => {
    let v = parseInt(hex.slice(i, i + 2), 16) / 255;
    return v <= 0.03928 ? v / 12.92 : Math.pow((v + 0.055) / 1.055, 2.4);
  });
  return 0.2126 * r + 0.7152 * g + 0.0722 * b;
};
const contrast = (a, b) => {
  const [x, y] = [relLum(a), relLum(b)];
  return (Math.max(x, y) + 0.05) / (Math.min(x, y) + 0.05);
};

// --- CIEDE2000, for the "a ramp must not vibrate" test ----------------------
// Two shades can step down in luminance correctly and still differ in hue,
// which shimmers when a game dithers them; contrast alone cannot see that.
const toLab = (hex) => {
  const [R, G, B] = [1, 3, 5].map((i) => {
    const v = parseInt(hex.slice(i, i + 2), 16) / 255;
    return v <= 0.03928 ? v / 12.92 : Math.pow((v + 0.055) / 1.055, 2.4);
  });
  let x = (0.4124 * R + 0.3576 * G + 0.1805 * B) / 0.95047;
  let y = 0.2126 * R + 0.7152 * G + 0.0722 * B;
  let z = (0.0193 * R + 0.1192 * G + 0.9505 * B) / 1.08883;
  const f = (t) => (t > 0.008856 ? Math.cbrt(t) : 7.787 * t + 16 / 116);
  [x, y, z] = [f(x), f(y), f(z)];
  return [116 * y - 16, 500 * (x - y), 200 * (y - z)];
};
const deltaE2000 = (c1, c2) => {
  const [L1, a1, b1] = toLab(c1), [L2, a2, b2] = toLab(c2);
  const rad = Math.PI / 180, deg = 180 / Math.PI;
  const Cb = (Math.hypot(a1, b1) + Math.hypot(a2, b2)) / 2;
  const G = 0.5 * (1 - Math.sqrt(Cb ** 7 / (Cb ** 7 + 25 ** 7)));
  const A1 = (1 + G) * a1, A2 = (1 + G) * a2;
  const Cp1 = Math.hypot(A1, b1), Cp2 = Math.hypot(A2, b2);
  const hue = (a, b) => { const x = Math.atan2(b, a) * deg; return x < 0 ? x + 360 : x; };
  const h1 = Cp1 === 0 ? 0 : hue(A1, b1), h2 = Cp2 === 0 ? 0 : hue(A2, b2);
  const dL = L2 - L1, dC = Cp2 - Cp1;
  let dh = 0;
  if (Cp1 * Cp2 !== 0) {
    dh = h2 - h1;
    if (dh > 180) dh -= 360; else if (dh < -180) dh += 360;
  }
  const dH = 2 * Math.sqrt(Cp1 * Cp2) * Math.sin((dh / 2) * rad);
  const Lb = (L1 + L2) / 2, Cbp = (Cp1 + Cp2) / 2;
  let hb;
  if (Cp1 * Cp2 === 0) hb = h1 + h2;
  else if (Math.abs(h1 - h2) <= 180) hb = (h1 + h2) / 2;
  else hb = h1 + h2 < 360 ? (h1 + h2 + 360) / 2 : (h1 + h2 - 360) / 2;
  const T = 1 - 0.17 * Math.cos((hb - 30) * rad) + 0.24 * Math.cos(2 * hb * rad)
    + 0.32 * Math.cos((3 * hb + 6) * rad) - 0.20 * Math.cos((4 * hb - 63) * rad);
  const Sl = 1 + (0.015 * (Lb - 50) ** 2) / Math.sqrt(20 + (Lb - 50) ** 2);
  const Sc = 1 + 0.045 * Cbp, Sh = 1 + 0.015 * Cbp * T;
  const Rt = -2 * Math.sqrt(Cbp ** 7 / (Cbp ** 7 + 25 ** 7))
    * Math.sin(60 * Math.exp(-(((hb - 275) / 25) ** 2)) * rad);
  return Math.sqrt((dL / Sl) ** 2 + (dC / Sc) ** 2 + (dH / Sh) ** 2
    + Rt * (dC / Sc) * (dH / Sh));
};

// detectMonoPanel reads only byte 0x143 (CGB flag) but length-checks a full header.
const cart = (cgbFlag) => {
  const b = new Uint8Array(0x200);
  b[0x143] = cgbFlag;
  return b;
};

const loadWithGame = async (opts = {}) => {
  const h = await loadApp(opts);
  h.sandbox.FS.files.set("rom.gb", cart(0x00));
  h.api.detectMonoPanel("rom.gb");
  return h;
};

// ── Mode selection ──────────────────────────────────────────────────────────

test("the default mode is Night's shades", async () => {
  // A black-and-white game draws in GB_DEFAULT_SHADES unless the player picks
  // otherwise: display colours, like any chosen palette (the LCD colour model
  // is for the core's own values, which no front end shows any more).
  const h = await loadApp();
  assert.equal(h.api.gbPaletteMode, "default");
  eq(h.api.gbPaletteColors(), ["#f7f3ff", "#c6b0ff", "#a26fcf", "#3a2463"]);
});

test("only one source is ever in force", async () => {
  const h = await loadApp();
  const custom = ["#ffffff", "#aaaaaa", "#555555", "#000000"];
  h.api.gbPaletteCustom = custom;

  h.api.gbPaletteMode = "custom";
  eq(h.api.gbPaletteColors(), custom);

  // Switching to "theme" does not lose the custom colours.
  h.api.gbPaletteMode = "theme";
  eq(h.api.gbPaletteColors(), h.api.GB_THEME_PALETTES.night);
  eq(h.api.gbPaletteCustom, custom);

  h.api.gbPaletteMode = "default";
  eq(h.api.gbPaletteColors(), h.api.GB_DEFAULT_SHADES);
});

test("theme mode tracks the app theme, live", async () => {
  const h = await loadApp();
  h.api.gbPaletteMode = "theme";
  eq(h.api.gbPaletteColors(), h.api.GB_THEME_PALETTES.night,
    "Night is the default theme");

  h.api.applyTheme("dmg");
  eq(h.api.gbPaletteColors(), h.api.GB_THEME_PALETTES.dmg,
    "a theme switch has to re-derive the palette — it is derived, not stored");

  h.api.applyTheme("famicom");
  eq(h.api.gbPaletteColors(), h.api.GB_THEME_PALETTES.famicom);
});

test("theme mode survives a theme this build no longer has", async () => {
  // "emerald" was renamed "kiwi"; a stale stored value must resolve through
  // the picker's migration, not fall through to undefined.
  const h = await loadApp({ localStorageSeed: { dingbat_theme: "emerald" } });
  h.api.gbPaletteMode = "theme";
  eq(h.api.gbPaletteColors(), h.api.GB_THEME_PALETTES.kiwi);

  h.api.applyTheme("not-a-theme");
  eq(h.api.gbPaletteColors(), h.api.GB_THEME_PALETTES.night);

  // Amber is the stylesheet's base (no data-theme attribute): still its own.
  h.api.applyTheme("amber");
  eq(h.api.gbPaletteColors(), h.api.GB_THEME_PALETTES.amber);
});

test("the mode chips drive the setting", async () => {
  const h = await loadApp();
  h.api.setGbPaletteMode("theme");
  assert.equal(h.api.gbPaletteMode, "theme");

  h.api.setGbPaletteMode("nonsense");
  assert.equal(h.api.gbPaletteMode, "default");
});

test("the colour pickers are shown only in Custom mode", async () => {
  const h = await loadApp();
  const row = h.elements.get("gb-palette-custom-row");
  assert.equal(row.hidden, true, "default");
  h.api.setGbPaletteMode("theme");
  assert.equal(row.hidden, true, "theme");
  h.api.setGbPaletteMode("custom");
  assert.equal(row.hidden, false, "custom");
});

test("picking a shade edits that shade and only that shade", async () => {
  const h = await loadApp();
  h.api.gbPaletteMode = "custom";
  const input = h.elements.get("gb-palette-shade-2");
  input.value = "#123456";
  await input.dispatch("input");
  eq(h.api.gbPaletteColors(),
     [h.api.GB_DEFAULT_SHADES[0], h.api.GB_DEFAULT_SHADES[1], "#123456", h.api.GB_DEFAULT_SHADES[3]]);
});

// ── Persistence ─────────────────────────────────────────────────────────────

test("mode and custom colours survive a reload", async () => {
  const h = await loadApp();
  h.api.setGbPaletteMode("custom");
  const input = h.elements.get("gb-palette-shade-0");
  input.value = "#ABCDEF";
  await input.dispatch("input");
  await settle();

  const stored = h.idb.get("gb-palette");
  assert.equal(stored.mode, "custom");
  assert.equal(stored.custom[0], "#abcdef");

  const h2 = await loadApp();
  h2.idb.set("gb-palette", stored);
  await h2.api.loadGbPalette();
  assert.equal(h2.api.gbPaletteMode, "custom");
  assert.equal(h2.api.gbPaletteColors()[0], "#abcdef");
});

test("a corrupt stored palette falls back instead of reaching the shader", async () => {
  const h = await loadApp();
  h.idb.set("gb-palette", { mode: "custom", custom: ["#fff", 7, null] });
  await h.api.loadGbPalette();
  assert.equal(h.api.gbPaletteMode, "custom");
  eq(h.api.gbPaletteColors(), h.api.GB_DEFAULT_SHADES,
    "a half-written record must not put non-colours in front of the renderer");
});

test("the palette record is a settings key", async () => {
  const h = await loadApp();
  assert.ok(h.api.SETTINGS_KEYS.includes("gb-palette"),
    "left out of SETTINGS_KEYS, the palette would survive Reset all settings " +
    "and be treated as game data by the delete paths");
});

// ── Reset ───────────────────────────────────────────────────────────────────

test("the palette's own Reset puts the custom shades back and nothing else", async () => {
  const h = await loadApp();
  h.api.setGbPaletteMode("custom");
  const input = h.elements.get("gb-palette-shade-1");
  input.value = "#00ff00";
  await input.dispatch("input");

  await h.api.setRunahead(2);
  await settle();

  await h.elements.get("gb-palette-reset").dispatch("click");
  await settle();

  assert.equal(h.api.gbPaletteMode, "custom", "Custom stays chosen: its wells do not close under the press");
  eq(h.api.gbPaletteCustom, h.api.GB_DEFAULT_SHADES);
  eq(h.api.gbPaletteColors(), h.api.GB_DEFAULT_SHADES);
  eq(h.idb.get("gb-palette"), { mode: "custom", custom: h.api.GB_DEFAULT_SHADES });

  assert.equal(h.api.runaheadFrames, 2,
    "this Reset is scoped to the palette — the whole point of it existing " +
    "separately from Reset all settings");
  assert.equal(h.idb.get("runahead"), 2);
});

test("the palette's Reset is off while the custom shades are untouched", async () => {
  const h = await loadApp();
  const reset = h.elements.get("gb-palette-reset");
  h.api.setGbPaletteMode("default");
  assert.equal(reset.disabled, true, "the default palette: nothing to reset");
  h.api.setGbPaletteMode("custom");
  assert.equal(reset.disabled, true, "Custom chosen, its shades as they came: still nothing");
  const input = h.elements.get("gb-palette-shade-2");
  input.value = "#00ff00";
  await input.dispatch("input");
  assert.equal(reset.disabled, false, "a shade changed: on");
  await reset.dispatch("click");
  await settle();
  assert.equal(reset.disabled, true, "reset: off again");
});

test("the palette's Reset is off under Super Game Boy colour, with the rest of its row", async () => {
  const h = await loadApp();
  const reset = h.elements.get("gb-palette-reset");
  h.api.setGbPaletteMode("custom");
  const input = h.elements.get("gb-palette-shade-2");
  input.value = "#00ff00";
  await input.dispatch("input");
  assert.equal(reset.disabled, false, "a shade changed: on");
  h.runIn(`currentRomName = "sgb.gb"; Module._wasm_sgb_active = () => 1;`);
  h.api.setGbPaletteMode("custom");
  assert.equal(reset.disabled, true, "SGB colour: no shades to replace, nothing to reset here");
});

test("Reset all settings also clears the palette", async () => {
  const h = await loadApp();
  h.api.gbPaletteMode = "theme";
  h.idb.set("gb-palette", { mode: "theme", custom: h.api.GB_DEFAULT_SHADES });
  await h.api.resetAllSettings();
  await settle();
  assert.equal(h.api.gbPaletteMode, "default");
  assert.equal(h.idb.has("gb-palette"), false);
});

// ── Monochrome gate ─────────────────────────────────────────────────────────

test("only a monochrome cartridge gets a shade palette", async () => {
  const h = await loadApp();
  const set = (name, bytes) => h.sandbox.FS.files.set(name, bytes);

  set("rom.gb", cart(0x00));
  h.api.detectMonoPanel("rom.gb");
  assert.equal(h.api.gbMonoPanel, true, "a plain DMG cartridge");

  set("rom.gbc", cart(0x80));
  h.api.detectMonoPanel("rom.gbc");
  assert.equal(h.api.gbMonoPanel, false, "CGB-enhanced draws its own colours");

  set("rom.gbc", cart(0xC0));
  h.api.detectMonoPanel("rom.gbc");
  assert.equal(h.api.gbMonoPanel, false, "CGB-only draws its own colours");

  set("rom.gba", cart(0x00));
  h.api.detectMonoPanel("rom.gba");
  assert.equal(h.api.gbMonoPanel, false, "GBA has no DMG shades at all");
});

test("a CGB boot ROM colourises mono carts, so the palette stands down", async () => {
  const h = await loadApp();
  h.sandbox.FS.files.set("rom.gb", cart(0x00));
  // The core's rule: bigger than the 256-byte DMG boot ROM = a CGB boot ROM,
  // which colourises a monochrome game itself.
  h.sandbox.FS.files.set("bootrom.bin", new Uint8Array(0x900));
  h.api.detectMonoPanel("rom.gb");
  assert.equal(h.api.gbMonoPanel, false);

  h.sandbox.FS.files.set("bootrom.bin", new Uint8Array(0x100));
  h.api.detectMonoPanel("rom.gb");
  assert.equal(h.api.gbMonoPanel, true, "a DMG-sized boot ROM changes nothing");
});

test("a truncated or missing ROM is not treated as monochrome", async () => {
  const h = await loadWithGame();
  assert.equal(h.api.gbMonoPanel, true);
  h.sandbox.FS.files.set("rom.gb", new Uint8Array(8));
  h.api.detectMonoPanel("rom.gb");
  assert.equal(h.api.gbMonoPanel, false);
  h.api.detectMonoPanel("nothing-here.gb");
  assert.equal(h.api.gbMonoPanel, false);
});

test("a load has chosen the palette by the time the game is on screen", async () => {
  // Decided after the load's storage reads, it left the first frames (half a
  // second of them on a slow read) in the core's greys.
  const h = await loadApp();
  h.runIn(`
    Module.ccall = () => 0;
    globalThis.__atReveal = [];
    const add = document.body.classList.add.bind(document.body.classList);
    document.body.classList.add = (...c) => {
      if (c.includes("running")) __atReveal.push(gbMonoPanel);
      add(...c);
    };
    0`);
  h.sandbox.FS.files.set("rom.gb", cart(0x00));
  h.sandbox.FS.files.set("rom.gbc", cart(0x80));
  await h.runIn(`loadRom("rom.gb", "Mono.gb")`);
  await h.runIn(`loadRom("rom.gbc", "Color.gbc")`);
  eq(h.runIn("__atReveal"), [true, false]);
});

// ── Pictures made off the screen ────────────────────────────────────────────
// Library tiles, save slots, the paused hero and the strips come from the
// core's framebuffer, not the shader, so they repeat its substitution.

test("a picture's pixels take the palette the screen does", async () => {
  const h = await loadApp();
  const shades = [[10, 20, 30], [40, 50, 60], [70, 80, 90], [100, 110, 120]];
  // The core's four values land exactly on their entries.
  [0x7FFF, 0x56B5, 0x294A, 0x0000].forEach((v, i) => eq(h.api.dmgShadeRgb(v, shades), shades[i]));
  // A pixel settling between shades 0 and 1 (grey 27 of 31..21) mixes them.
  const g = 27;
  eq(h.api.dmgShadeRgb(g | (g << 5) | (g << 10), shades), [22, 32, 42]);
  // A colour off the ramp keeps its own colour.
  assert.equal(h.api.dmgShadeRgb(0x001F, shades), null, "pure red");
  assert.equal(h.api.dmgShadeRgb(0x7C00, shades), null, "pure blue");
});

test("only a monochrome game's pictures are recoloured, in the palette in force", async () => {
  const h = await loadApp();
  assert.equal(h.api.pictureShades(), null, "no game");
  const hw = await loadWithGame();
  eq(hw.api.pictureShades(), [[0xf7, 0xf3, 0xff], [0xc6, 0xb0, 0xff], [0xa2, 0x6f, 0xcf], [0x3a, 0x24, 0x63]]);
  hw.api.gbPaletteCustom = ["#ffffff", "#aaaaaa", "#555555", "#000000"];
  hw.api.gbPaletteMode = "custom";
  eq(hw.api.pictureShades(), [[255, 255, 255], [170, 170, 170], [85, 85, 85], [0, 0, 0]]);
  // The thumbnail batch asks about its own game, not the one on screen.
  hw.sandbox.FS.files.set("other.gbc", cart(0x80));
  assert.equal(hw.api.pictureShades(hw.api.isMonoPanelRom("other.gbc")), null);
});

// ── The shipped theme palettes ──────────────────────────────────────────────

test("every app theme has a palette", async () => {
  const h = await loadApp();
  for (const name of h.api.THEME_NAMES) {
    assert.ok(h.api.GB_THEME_PALETTES[name],
      `theme "${name}" has no Game Boy palette — "Match app theme" would ` +
      `silently fall back to Amber on it`);
  }
});

test("every theme palette is a usable four-shade ramp", async () => {
  const h = await loadApp();
  const ramps = { default: h.api.GB_DEFAULT_SHADES, ...h.api.GB_THEME_PALETTES };
  for (const [name, pal] of Object.entries(ramps)) {
    assert.equal(pal.length, 4, name);
    for (const c of pal) assert.match(c, /^#[0-9a-f]{6}$/, name + ": " + c);

    // Monotonically darkening: a ramp that wanders inverts sprites against
    // their backgrounds.
    const L = pal.map(relLum);
    for (let i = 1; i < 4; i++) {
      assert.ok(L[i] < L[i - 1],
        `${name}: shade ${i} is not darker than shade ${i - 1}`);
    }

    // 1.4:1 floor, just under the hardware ramp's tightest step (1.64:1).
    for (let i = 1; i < 4; i++) {
      const c = contrast(pal[i - 1], pal[i]);
      assert.ok(c >= 1.4,
        `${name}: shades ${i - 1}/${i} collapse (${c.toFixed(2)}:1)`);
    }
    const ends = contrast(pal[0], pal[3]);
    assert.ok(ends >= 7, `${name}: ends only ${ends.toFixed(2)}:1 apart`);
  }
});

test("no two adjacent shades are too far apart to dither together", async () => {
  // Games dither adjacent shades pixel by pixel, which only blends if the
  // pair reads as one tone. Ceiling just above the widest shipped step
  // (`light`, 40.1 dE on its 2->3 step); the pea-green -> magenta ramp this
  // caught was 74 dE.
  const MAX_ADJACENT_DE = 45;
  const h = await loadApp();
  const ramps = { default: h.api.GB_DEFAULT_SHADES, ...h.api.GB_THEME_PALETTES };
  for (const [name, pal] of Object.entries(ramps)) {
    for (let i = 1; i < 4; i++) {
      const d = deltaE2000(pal[i - 1], pal[i]);
      assert.ok(d <= MAX_ADJACENT_DE,
        `${name}: shades ${i - 1}/${i} are ${d.toFixed(1)} dE2000 apart — too ` +
        `far to dither against each other (ceiling ${MAX_ADJACENT_DE})`);
    }
  }
});

test("each theme palette actually contains one of its theme's colours", async () => {
  // The theme's main colour appears verbatim, checked against styles.css
  // tokens. dmg is pinned to --btn-ab-top, not --accent: its pea-green accent
  // vibrates against the magenta when dithered (the adjacent-dE test).
  const h = await loadApp();
  const mainColorOf = {
    night: "#b79cff", amber: "#ffb04d", black: "#b79cff", light: "#9c5400",
    indigo: "#7f6ae7", fuchsia: "#e8739a", glacier: "#769be5",
    kiwi: "#6ee126", dmg: "#b4aca9", "atomic-purple": "#c36ee7",
    daiei: "#eb7c33", famicom: "#b99c68",
  };
  for (const [name, main] of Object.entries(mainColorOf)) {
    assert.ok(h.api.GB_THEME_PALETTES[name].includes(main),
      `${name}: the theme's main colour ${main} is not one of the four shades`);
  }
});
