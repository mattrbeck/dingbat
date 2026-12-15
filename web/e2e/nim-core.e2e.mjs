// The Nim core while the page still carries it (index.js "Rust core"): with
// the switch off, and when the Rust core will not compile, the page runs a
// game on the Nim build of em.js and em.wasm. Needs both builds and an
// index.html stamped with the Rust core's size, as test.yml's wasm job
// leaves them.
//
//   node --test e2e/nim-core.e2e.mjs    # from web/

import { test, after } from "node:test";
import assert from "node:assert/strict";
import { existsSync, readFileSync } from "node:fs";
import { join } from "node:path";
import { createRequire } from "node:module";
import { serveWeb, builtWeb, WEB } from "./devices.mjs";
import { synctestRom } from "./synctest-rom.mjs";

const playwright = createRequire(join(WEB, "package.json"))("playwright");
const stamped = /name="dingbat-rust-core-bytes" content="\d+"/.test(readFileSync(join(WEB, "index.html"), "utf8"));
const skip = !builtWeb() ? "web/em.wasm not built (nim c -d:emscripten src/dingbat_wasm.nim)"
  : !existsSync(join(WEB, "rust/em.wasm")) || !stamped ? "no stamped Rust core beside it (test.yml's wasm job)"
  : false;
const engine = process.env.DINGBAT_E2E_NO_CHROMIUM ? "webkit" : "chromium";

let web = null;
let browser = null;
after(async () => { await browser?.close(); web?.close(); });

// A page that booted on `dir`'s em.wasm and plays a game there.
const plays = async (page, dir) => {
  await page.waitForFunction(() => typeof Module !== "undefined" && runtimeReady && typeof db !== "undefined" && !!db,
                             null, { timeout: 60000 });
  assert.equal(await page.evaluate(() => CORE_DIR), dir);
  const wasm = await page.evaluate(() => performance.getEntriesByType("resource")
    .map((e) => new URL(e.name).pathname).filter((p) => p.endsWith("em.wasm")));
  assert.deepEqual(wasm, ["/" + dir + "em.wasm"]);
  await page.evaluate(async (rom) => {
    await dbPut(romKey("Sync.gb"), { name: "Sync.gb", data: new Uint8Array(rom) });
    await bumpRecentIndex("Sync.gb");
    await openLibraryGame("Sync.gb", { resume: false });
  }, Array.from(synctestRom()));
  await page.waitForFunction(() => currentOriginalName === "Sync.gb" && document.body.classList.contains("running"),
                             null, { timeout: 20000 });
  await page.evaluate(() => {
    window.__ticks = 0;
    const tick = Module._loop_tick;
    Module._loop_tick = (...a) => { window.__ticks++; return tick(...a); };
  });
  await page.waitForFunction(() => window.__ticks > 30, null, { timeout: 20000 });
};

test("the Nim core runs a game with the Rust core switched off, and when the Rust one cannot compile",
  { skip, timeout: 180000 }, async () => {
    web ??= await serveWeb();
    browser = await playwright[engine].launch({ headless: true });

    const ctx = await browser.newContext({ viewport: { width: 1000, height: 800 }, serviceWorkers: "block" });
    const page = await ctx.newPage();
    await page.goto(web.url);
    await plays(page, "rust/");
    await ctx.close();

    const off = await browser.newContext({ viewport: { width: 1000, height: 800 }, serviceWorkers: "block" });
    await off.addInitScript(() => localStorage.setItem("rust-core", "0"));
    const p2 = await off.newPage();
    await p2.goto(web.url);
    await plays(p2, "");
    await off.close();

    // A Rust em.wasm this browser will not compile: the page reloads onto
    // the Nim core for the session.
    const old = await browser.newContext({ viewport: { width: 1000, height: 800 }, serviceWorkers: "block" });
    await old.route((url) => url.pathname === "/rust/em.wasm", (route) => route.fulfill({
      status: 200, contentType: "application/wasm",
      body: Buffer.from([0, 0x61, 0x73, 0x6d, 1, 0, 0, 0, 0xff, 0xff]) }));
    const p3 = await old.newPage();
    await p3.goto(web.url);
    await p3.waitForFunction(() => typeof CORE_DIR !== "undefined" && CORE_DIR === "", null, { timeout: 60000 });
    await plays(p3, "");
    assert.equal(await p3.evaluate(() => sessionStorage.getItem("rust-core-skip")), "1");
    await old.close();
  });
