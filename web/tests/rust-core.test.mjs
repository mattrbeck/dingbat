// The Rust core switch (index.js "Rust core") as the published site runs it:
// the row shows where the deploy stamped the Rust core's size into
// index.html (no request of its own), the download progress counts that
// core's bytes, and a page whose chosen Rust core cannot be had goes back to
// the Nim one: a 404 anywhere, or under the service worker a fetch it failed
// (offline with no copy, or a deploy that has moved on), since the worker
// holds the Nim core. Elsewhere a failed fetch is a connection problem: the
// choice stays and Try Again asks again.

import test from "node:test";
import assert from "node:assert/strict";
import { loadApp } from "./helpers.mjs";

const RUST = { "rust-core": "1" };
const STAMPED = { "dingbat-core-bytes": "4000000", "dingbat-rust-core-bytes": "3000000" };
const has = (app, c) => app.document.body.classList.contains(c);
const settle = () => new Promise((r) => setTimeout(r, 0));

test("the switch shows where the deploy stamped the Rust core, and only there", async () => {
  const plain = await loadApp();
  assert.equal(has(plain, "has-rust-core"), false);
  assert.equal(plain.fetchCalls.filter((c) => c.url.startsWith("rust/")).length, 0);
  const stamped = await loadApp({ meta: STAMPED });
  assert.equal(has(stamped, "has-rust-core"), true);
  assert.equal(has(stamped, "rust-core-on"), false, "shown, not running");
  assert.equal(stamped.fetchCalls.filter((c) => c.url.startsWith("rust/")).length, 0,
               "nothing of the Rust core fetched for a Nim player");
});

test("while it runs the switch shows even with no stamp, and the page says so", async () => {
  const app = await loadApp({ localStorageSeed: RUST });
  assert.equal(has(app, "has-rust-core"), true);
  assert.equal(has(app, "rust-core-on"), true);
  assert.equal(app.runIn("CORE_DIR"), "rust/");
  assert.match(await app.runIn("logContext()"), /\| core:rust \|/);
  const nim = await loadApp();
  assert.match(await nim.runIn("logContext()"), /\| core:nim \|/);
});

test("the download's progress counts the core that loads", async () => {
  assert.equal((await loadApp({ meta: STAMPED })).runIn("CORE_BYTES"), 4000000);
  assert.equal((await loadApp({ meta: STAMPED, localStorageSeed: RUST })).runIn("CORE_BYTES"), 3000000);
});

const fetchCore = async (app) => {
  await app.runIn("fetchCore({})").catch(() => {});
  return { kept: app.localStorage.getItem("rust-core") === "1", reloads: app.state.reloads };
};
const rejected = () => Promise.reject(new TypeError("Failed to fetch"));
const notFound = async () => ({ ok: false, status: 404, headers: { get: () => null } });

test("a Rust core the service worker cannot give goes back to the Nim core", async () => {
  const app = await loadApp({ localStorageSeed: RUST, serviceWorker: { controlled: true } });
  app.setFetch(rejected);
  assert.deepEqual(await fetchCore(app), { kept: false, reloads: 1 });
  assert.ok(app.fetchCalls.some((c) => c.url === "rust/em.wasm"));
});

test("a 404 for the Rust core goes back to the Nim core, with or without the worker", async () => {
  for (const serviceWorker of [false, { controlled: true }]) {
    const app = await loadApp({ localStorageSeed: RUST, serviceWorker });
    app.setFetch(notFound);
    assert.deepEqual(await fetchCore(app), { kept: false, reloads: 1 });
  }
});

test("a failed fetch with no worker in charge keeps the choice (Try Again)", async () => {
  const app = await loadApp({ localStorageSeed: RUST });
  app.setFetch(rejected);
  assert.deepEqual(await fetchCore(app), { kept: true, reloads: 0 });
});

test("the Nim core's failures never touch the stored choice or reload", async () => {
  for (const impl of [rejected, notFound]) {
    const app = await loadApp({ serviceWorker: { controlled: true } });
    app.setFetch(impl);
    assert.deepEqual(await fetchCore(app), { kept: false, reloads: 0 });
  }
});

test("em.js of the Rust core failing under the worker goes back to the Nim core", async () => {
  const app = await loadApp({ localStorageSeed: RUST, serviceWorker: { controlled: true } });
  // em.wasm is held, em.js is not: only the script fails.
  app.setFetch(async () => ({ ok: true, status: 200, headers: { get: () => null } }));
  app.runIn("loadCoreScript()");
  const s = app.document.body.children.find((c) => c.tagName === "SCRIPT");
  assert.equal(s.src, "rust/em.js");
  s.onerror();
  await settle();
  assert.equal(app.localStorage.getItem("rust-core"), null);
  assert.equal(app.state.reloads, 1);
});
