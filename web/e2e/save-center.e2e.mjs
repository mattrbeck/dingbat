// A real download crosses the browser storage boundary. Only test input,
// checkpoint timing and inspection use the app's internals.
import test from "node:test";
import assert from "node:assert/strict";
import { chromium, webkit } from "playwright";
import { builtWeb, NOT_BUILT, serveWeb, GAME } from "./devices.mjs";
import { synctestRom } from "./synctest-rom.mjs";

const pick = async (page, selector, file) => {
  const [chooser] = await Promise.all([page.waitForEvent("filechooser"), page.locator(selector).first().click()]);
  await chooser.setFiles(file);
};
const add = "#home-load:visible, #lib-add:visible, #home-solo-add:visible";
const running = page => page.waitForFunction(() => !paused && document.body.classList.contains("running") &&
  logLines.some(l => l.text.includes("bench (load)")));
const snapshot = page => page.evaluate(async game => {
  const { files } = await recoveryInventory(game);
  return files.map(({ path, data }) => [path, Array.from(data)]);
}, GAME);

const engines = process.env.DINGBAT_E2E_NO_CHROMIUM ? [webkit] : [chromium, webkit];
const channel = process.env.DINGBAT_E2E_CHROMIUM_CHANNEL;
for (const engine of engines) {
  test("Save Center restores a downloaded ZIP in a clean " + engine.name() + " profile",
    { skip: builtWeb() ? false : NOT_BUILT }, async t => {
      const site = await serveWeb();
      t.after(() => site.close());
      const browser = await engine.launch(engine === chromium && channel ? { channel } : {});
      t.after(() => browser.close());
      const fresh = async () => {
        const page = await browser.newPage({ hasTouch: true, isMobile: true, viewport: { width: 390, height: 844 } });
        await page.goto(site.url);
        await page.waitForFunction(() => typeof db !== "undefined" && db && runtimeReady);
        assert.equal(await page.evaluate(async () => (await dbKeys()).some(k =>
          /^(rom|save|state|stateauto|ckpt\d*):/.test(k))), false);
        await page.evaluate(() => dbPut(THUMBS_OFFER_KEY, Date.now()));
        return page;
      };
      const rom = { name: GAME, mimeType: "application/octet-stream", buffer: Buffer.from(synctestRom()) };
      const source = await fresh();
      await pick(source, add, rom);
      await running(source);
      await source.evaluate(async () => {
        paused = true;
        for (const frames of [10, 20]) {
          Module._setInput(4, 1);
          for (let i = 0; i < frames; i++) Module._loop_tick();
          Module._setInput(4, 0);
          runPlayMs += 600000;
          sessionMoved = true;
          await persistSave(currentRomName, currentOriginalName);
          if (frames === 10) await saveToSlot(0);
          await takeCheckpoint();
        }
        await openMomentsModal(currentOriginalName);
      });
      const expected = await snapshot(source);
      assert.equal(expected.length, 4, "battery, quick slot, session and earlier checkpoint");
      const [download] = await Promise.all([source.waitForEvent("download"), source.click("#moments-backup")]);
      const parts = [];
      for await (const part of await download.createReadStream()) parts.push(part);
      const archive = { name: download.suggestedFilename(), mimeType: "application/zip", buffer: Buffer.concat(parts) };
      await source.getByText("Backup downloaded", { exact: true }).first().waitFor();
      await source.getByRole("button", { name: "Done", exact: true }).click();
      await source.locator("#moments-grid .state-slot").first().waitFor();
      await source.evaluate(async () => {
        closeMomentsModal();
        crashes.games[currentOriginalName] = { streak: 2 };
        await openMomentsModal(currentOriginalName, { crash: true });
      });
      for (const [width, height] of [[320, 568], [667, 320], [844, 390]]) {
        await source.setViewportSize({ width, height });
        const rows = source.locator("#moments-grid .state-slot");
        await rows.first().click();
        const latest = await source.locator("#moments-resume").boundingBox();
        await rows.last().click();
        assert.equal(await source.locator("#moments-resume").getAttribute("aria-describedby"), "moments-note");
        assert.deepEqual(await source.locator("#moments-resume").boundingBox(), latest);
        for (const id of ["moments-from-save", "moments-resume"]) {
          const visible = await source.locator("#" + id).evaluate(el => {
            const r = el.getBoundingClientRect(), m = el.closest(".modal").getBoundingClientRect();
            return r.height > 0 && r.top >= Math.max(0, m.top) && r.bottom <= Math.min(innerHeight, m.bottom) &&
              r.left >= Math.max(0, m.left) && r.right <= Math.min(innerWidth, m.right) &&
              el.contains(document.elementFromPoint(r.x + r.width / 2, r.y + r.height / 2));
          });
          assert.ok(visible, id + " at " + width + "×" + height);
        }
      }
      await source.context().close();

      const target = await fresh();
      const other = Buffer.from(rom.buffer);
      other[other.length - 1] ^= 1;
      await pick(target, add, archive);
      await target.locator("#confirm-title").filter({ hasText: "Restore backup?" }).waitFor();
      await target.click("#confirm-cancel");
      await pick(target, "#home-restore", archive);
      await target.locator("#confirm-title").filter({ hasText: "Restore backup?" }).waitFor();
      assert.match(await target.locator("#confirm-text").innerText(), /synctest.*GB.*4 progress files/i);
      await pick(target, "#confirm-ok", { ...rom, buffer: other });
      await target.locator("#confirm-title").filter({ hasText: "doesn’t match" }).waitFor();
      assert.equal(await target.evaluate(async game => !!(await dbGet(romKey(game))), GAME), false);

      // The retry should ask for the ROM again, without reopening the ZIP.
      await pick(target, "#confirm-ok", rom);
      await target.locator("#moments-grid .state-slot").last().waitFor();
      assert.deepEqual(await snapshot(target), expected);
      if (engine === chromium) {
        await target.waitForFunction(() => Array.from(document.querySelectorAll("#moments-grid img"))
          .every(image => image.naturalWidth > 0));
      }
      await target.reload();
      await target.waitForFunction(() => typeof db !== "undefined" && db && runtimeReady);
      assert.deepEqual(await snapshot(target), expected);
      await target.locator(".home-tile-launch").first().click({ button: "right" });
      await target.getByText("Save Center", { exact: true }).filter({ visible: true }).first().click();
      await target.locator("#moments-grid .state-slot").last().click();
      await target.click("#moments-resume");
      await running(target);
      const progress = await target.evaluate(async () => {
        paused = true;
        Module._setInput(4, 1);
        Module._loop_tick();
        Module._wasm_flush_save?.();
        return [FS.readFile("rom.sav")[0] - 1, (await getKeptSave(currentOriginalName))?.data[0]];
      });
      assert.deepEqual(progress, [10, 30], "earlier frame resumed and displaced battery retained");
    });
}
