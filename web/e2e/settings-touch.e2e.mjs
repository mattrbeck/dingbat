// Settings on a touch screen, tapped with a finger: every button in its
// header, and each kind of row, does its own job. A touch screen grows
// small buttons' targets with an absolute ::after (styles.css, pointer:
// coarse); on a close button left unpositioned in a header row, that ::after
// once took the whole header as its box - on a phone Back closed Settings,
// and on a tablet so did a tap on a row of the list.
// Each tap lands on the middle of the button, as a finger does, and
// the page decides what was hit - nothing is clicked by name.
//
// Phones: an iPhone (WebKit, Safari's engine) and an Android phone
// (Chromium), where Settings is a page - the list, then one pane under a
// header with the way back. A tablet: an iPad, upright and on its side,
// where Settings is the list beside the pane, a sub-pane with its own way
// back up. What a layout does not show is not tapped.
//
//   node --test e2e/settings-touch.e2e.mjs    # from web/, after the wasm build

import { test, after } from "node:test";
import assert from "node:assert/strict";
import { join } from "node:path";
import { createRequire } from "node:module";
import { serveWeb, builtWeb, sleep, WEB, NOT_BUILT } from "./devices.mjs";

const playwright = createRequire(join(WEB, "package.json"))("playwright");
const skip = !builtWeb() ? NOT_BUILT : false;

let web = null;
const browsers = new Map();
const browser = async (engine) => {
  if (!browsers.has(engine)) browsers.set(engine, await playwright[engine].launch({ headless: true }));
  return browsers.get(engine);
};
after(async () => { for (const b of browsers.values()) await b.close(); web?.close(); });

// Where Settings is: open or not, and on the list (null) or which pane.
const where = (page) => page.evaluate(() => ({
  open: document.getElementById("settings-modal").classList.contains("open"),
  pane: settingsPane,
  hash: location.hash,
}));

const shown = (page, selector) => page.locator(selector).first().isVisible();

// A finger on the middle of what `selector` names, once it has stopped
// moving.
const tap = async (page, selector) => {
  const el = page.locator(selector).locator("visible=true").first();
  await el.waitFor({ state: "visible", timeout: 5000 });
  let box = null;
  for (let i = 0; i < 50; i++) {
    const now = await el.boundingBox();
    if (now && box && now.x === box.x && now.y === box.y &&
        now.width === box.width && now.height === box.height) break;
    box = now;
    await sleep(100);
  }
  assert.ok(box, selector + " has a box on screen");
  await page.touchscreen.tap(box.x + box.width / 2, box.y + box.height / 2);
  await sleep(150);
};

// Until Settings is where `want` says (each key given must match).
const settle = async (page, want, what) => {
  try {
    await page.waitForFunction((want) => {
      const now = {
        open: document.getElementById("settings-modal").classList.contains("open"),
        pane: settingsPane,
        hash: location.hash,
      };
      return Object.entries(want).every(([k, v]) => now[k] === v);
    }, want, { timeout: 3000 });
  } catch {
    assert.fail(what + ": wanted " + JSON.stringify(want) + ", got " + JSON.stringify(await where(page)));
  }
};

const DEVICES = [
  { engine: "webkit", descriptor: "iPhone 13 Mini", phone: true },
  { engine: "chromium", descriptor: "Pixel 7", phone: true },
  { engine: "webkit", descriptor: "iPad Pro 11", phone: false },
  { engine: "webkit", descriptor: "iPad Pro 11 landscape", phone: false },
];

for (const { engine, descriptor, phone } of DEVICES) {
  test(`Settings on a touch screen (${descriptor}): each button and row does its own job`,
       { skip, timeout: 120000 }, async (t) => {
    web ??= await serveWeb();
    const ctx = await (await browser(engine)).newContext(
      { ...playwright.devices[descriptor], serviceWorkers: "block" });
    const page = await ctx.newPage();
    const errors = [];
    // WebKit reports the sign-in broker's probe (no server here) as a page
    // error when the page reloads under it.
    page.on("pageerror", (e) => e.message.includes("due to access control checks") || errors.push(e.message));
    await page.goto(web.url);
    await page.waitForFunction(() => typeof db !== "undefined" && !!db, null, { timeout: 60000 });
    // The one-time offer to picture the library has been answered.
    await page.evaluate(() => dbPut(THUMBS_OFFER_KEY, Date.now()));
    await page.reload();
    await page.waitForFunction(() => typeof runtimeReady !== "undefined" && runtimeReady &&
      typeof db !== "undefined" && !!db, null, { timeout: 60000 });
    await sleep(500);

    // The touch styles are the ones under test, in the layout this device gets.
    const pointer = () => page.evaluate(() => ({
      coarse: matchMedia("(pointer: coarse)").matches,
      phone: matchMedia("(max-width: 759px)").matches,
      anyCoarse: matchMedia("(any-pointer: coarse)").matches,
      touchPoints: navigator.maxTouchPoints,
      width: innerWidth,
      mobileUA: /Mobile/.test(navigator.userAgent),
    }));
    let media = await pointer();
    if (!media.coarse) {
      // Once on CI's macOS runner the Pixel 7 was a fine pointer here (cause
      // unknown, not reproduced on a desk): say what else the emulation lost,
      // and go on only if it comes back.
      const lost = JSON.stringify(media);
      await page.waitForFunction(() => matchMedia("(pointer: coarse)").matches, null, { timeout: 3000 })
        .catch(() => {});
      media = await pointer();
      const note = `${descriptor} was not a coarse pointer after the reload: ${lost}; 3 s on: ${JSON.stringify(media)}`;
      assert.ok(media.coarse, "the screen is a coarse pointer (" + note + ")");
      t.diagnostic(note);
      console.log("::warning::settings-touch: " + note);
    }
    assert.equal(media.phone, phone, phone ? "Settings is a page" : "Settings is list and pane side by side");
    const row = (pane) => `#settings-rail a[data-pane="${pane}"]`;

    // Opened from the library's gear: a phone on the list, a tablet with a
    // pane beside it. The header's × closes it.
    await tap(page, "#settings-btn");
    await settle(page, phone ? { open: true, pane: null, hash: "#settings" } : { open: true },
                 "the gear opens Settings");
    // (Close sits where a phone's gear was, and sits out a double-tap's
    // second tap: 350 ms from the first frame shown, which a busy runner
    // draws late.)
    const takesClose = () => page.waitForFunction(() => !settingsJustOpened(), null, { timeout: 5000 });
    await takesClose();
    await tap(page, "#settings-close");
    await settle(page, { open: false, hash: "" }, "the × closes Settings");
    // A double-tap on the gear opens Settings and leaves it open. A busy
    // runner can spread the two taps until they are two separate ones, and
    // the second then does close it: such a pair is tapped again.
    const gear = await page.locator("#settings-btn").boundingBox();
    await page.evaluate(() => {
      window.__clicks = [];
      window.addEventListener("click", () => window.__clicks.push(performance.now()), true);
    });
    for (let tries = 1; ; tries++) {
      await page.evaluate(() => { window.__clicks.length = 0; });
      for (let i = 0; i < 2; i++) {
        await page.touchscreen.tap(gear.x + gear.width / 2, gear.y + gear.height / 2);
        await sleep(120);
      }
      await sleep(300);
      const apart = await page.evaluate(() => window.__clicks[1] - window.__clicks[0]);
      if (apart >= 300 && tries < 5) {
        t.diagnostic(`the taps came ${Math.round(apart)} ms apart: again`);
        if ((await where(page)).open) {
          await takesClose();
          await tap(page, "#settings-close");
        }
        await settle(page, { open: false, hash: "" }, "Settings is closed before the next double-tap");
        continue;
      }
      await settle(page, { open: true }, `a double-tap on the gear (${Math.round(apart)} ms) leaves Settings open`);
      break;
    }
    await takesClose();
    await tap(page, "#settings-close");
    await settle(page, { open: false, hash: "" }, "the × closes it");
    await tap(page, "#settings-btn");
    await settle(page, { open: true }, "the gear opens Settings again");

    // A row of the list opens its pane, at its address.
    await tap(page, row("audio"));
    await settle(page, { open: true, pane: "audio", hash: "#settings/audio" }, "the Audio row opens Audio");

    // A switch, a row that opens a sub-pane, and the way back up from it.
    const interp = await page.evaluate(() => fifoInterp);
    await tap(page, "label.s-row:has(#fifo-interp-toggle)");
    assert.equal(await page.evaluate(() => fifoInterp), !interp, "the Interpolation row turns it");
    await tap(page, "label.s-row:has(#fifo-interp-toggle)");
    assert.equal(await page.evaluate(() => fifoInterp), interp);
    await tap(page, '#settings-pane-audio a[data-pane="channels"]');
    await settle(page, { open: true, pane: "channels", hash: "#settings/channels" }, "the Channels row opens Channels");
    await tap(page, phone ? "#settings-back" : "#settings-pane-channels .s-up");
    await settle(page, { open: true, pane: "audio", hash: "#settings/audio" }, "the way back returns to Audio");

    // A phone's Back goes to the list, Settings staying open.
    if (phone) {
      await tap(page, "#settings-back");
      await settle(page, { open: true, pane: null, hash: "#settings" }, "Back returns to the list");
    } else {
      assert.equal(await shown(page, "#settings-back"), false, "beside the list there is nothing to go back to");
    }

    // A segmented row and a check list, each option its own target.
    await tap(page, row("play"));
    await settle(page, { open: true, pane: "play" }, "the Play row opens Play");
    await tap(page, '.s-seg-opt:has(input[name="runahead-picker"][value="2"])');
    assert.equal(await page.evaluate(() => runaheadFrames), 2, "the 2 segment sets run-ahead");
    await tap(page, '.s-seg-opt:has(input[name="runahead-picker"][value="0"])');
    assert.equal(await page.evaluate(() => runaheadFrames), 0);
    await tap(page, '.s-check:has(input[value="save"])');
    assert.equal(await page.evaluate(() => libraryOpen), "save", "the check row chooses it");
    await tap(page, '.s-check:has(input[value="resume"])');
    assert.equal(await page.evaluate(() => libraryOpen), "resume");

    // The browser's Back steps out a level, then out of Settings.
    if (phone) {
      await page.goBack();
      await settle(page, { open: true, pane: null }, "Back leaves the pane for the list");
    }
    await page.goBack();
    await settle(page, { open: false, hash: "" }, "Back leaves Settings");

    assert.deepEqual(errors, [], "no page errors");
    await ctx.close();
  });
}
