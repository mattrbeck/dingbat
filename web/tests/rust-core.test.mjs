// The Rust core switch (index.js "Rust core") as the published site runs it:
// where the deploy stamped the Rust core's size into index.html (no request
// of its own) the row shows and that core is the one that loads, unless the
// switch is off. The download progress counts the loading core's bytes, and
// a page whose Rust core cannot be had goes back to the Nim one for the
// session: a 404 anywhere, or under the service worker a fetch it failed
// (offline with no copy, or a deploy that has moved on), since the worker
// holds the Nim core. Elsewhere a failed fetch is a connection problem: the
// choice stays and Try Again asks again.

import test from "node:test";
import assert from "node:assert/strict";
import { loadApp } from "./helpers.mjs";

const RUST = { "rust-core": "1" };
const NIM = { "rust-core": "0" };
const STAMPED = { "dingbat-core-bytes": "4000000", "dingbat-rust-core-bytes": "3000000" };
const has = (app, c) => app.document.body.classList.contains(c);
const settle = () => new Promise((r) => setTimeout(r, 0));

test("the switch shows where the deploy stamped the Rust core, and only there", async () => {
  const plain = await loadApp();
  assert.equal(has(plain, "has-rust-core"), false);
  assert.equal(plain.runIn("CORE_DIR"), "");
  assert.equal(plain.fetchCalls.filter((c) => c.url.startsWith("rust/")).length, 0);
  const stamped = await loadApp({ meta: STAMPED });
  assert.equal(has(stamped, "has-rust-core"), true);
});

test("a build that carries the Rust core runs it, unless the switch is off", async () => {
  const stamped = await loadApp({ meta: STAMPED });
  assert.equal(has(stamped, "rust-core-on"), true);
  assert.equal(has(stamped, "nim-core-on"), false);
  assert.equal(stamped.runIn("CORE_DIR"), "rust/");
  assert.equal(stamped.elements.get("rust-core-toggle").checked, true);
  assert.match((await stamped.runIn("logContext()")).line, /\| core:rust \|/);
  const off = await loadApp({ meta: STAMPED, localStorageSeed: NIM });
  assert.equal(has(off, "rust-core-on"), false, "shown, not running");
  assert.equal(has(off, "nim-core-on"), true, "the version names the fallback");
  assert.equal(off.runIn("CORE_DIR"), "");
  assert.equal(off.elements.get("rust-core-toggle").checked, false);
  assert.equal(off.fetchCalls.filter((c) => c.url.startsWith("rust/")).length, 0,
               "nothing of the Rust core fetched for a Nim player");
});

test("the switch stores off as a choice and on as the default", async () => {
  const app = await loadApp({ meta: STAMPED, sessionStorageSeed: { "rust-core-skip": "1" } });
  assert.equal(app.runIn("CORE_DIR"), "", "the session that found it missing");
  const t = app.elements.get("rust-core-toggle");
  t.checked = true;
  t.dispatch("change");
  assert.equal(app.localStorage.getItem("rust-core"), null);
  assert.equal(app.sessionStorage.getItem("rust-core-skip"), null, "asked for: tried again");
  t.checked = false;
  t.dispatch("change");
  assert.equal(app.localStorage.getItem("rust-core"), "0");
  // No Rust core beside this build: on has to be said.
  const bare = await loadApp({ localStorageSeed: RUST });
  const b = bare.elements.get("rust-core-toggle");
  b.checked = false;
  b.dispatch("change");
  b.checked = true;
  b.dispatch("change");
  assert.equal(bare.localStorage.getItem("rust-core"), "1");
});

test("while it runs the switch shows even with no stamp, and the page says so", async () => {
  const app = await loadApp({ localStorageSeed: RUST });
  assert.equal(has(app, "has-rust-core"), true);
  assert.equal(has(app, "rust-core-on"), true);
  assert.equal(app.runIn("CORE_DIR"), "rust/");
  assert.match((await app.runIn("logContext()")).line, /\| core:rust \|/);
  const nim = await loadApp();
  assert.match((await nim.runIn("logContext()")).line, /\| core:nim \|/);
});

test("the download's progress counts the core that loads", async () => {
  assert.equal((await loadApp({ meta: STAMPED, localStorageSeed: NIM })).runIn("CORE_BYTES"), 4000000);
  assert.equal((await loadApp({ meta: STAMPED })).runIn("CORE_BYTES"), 3000000);
});

const fetchCore = async (app) => {
  await app.runIn("fetchCore({})").catch(() => {});
  return { kept: app.localStorage.getItem("rust-core") === "1", reloads: app.state.reloads };
};
const skipped = (app) => app.sessionStorage.getItem("rust-core-skip") === "1";
const rejected = () => Promise.reject(new TypeError("Failed to fetch"));
const notFound = async () => ({ ok: false, status: 404, headers: { get: () => null } });

test("a Rust core the service worker cannot give goes back to the Nim core", async () => {
  const app = await loadApp({ localStorageSeed: RUST, serviceWorker: { controlled: true } });
  app.setFetch(rejected);
  assert.deepEqual(await fetchCore(app), { kept: false, reloads: 1 });
  assert.ok(app.fetchCalls.some((c) => c.url === "rust/em.wasm"));
  assert.equal(skipped(app), true);
});

test("the default Rust core failing falls back for the session, and the switch stays as it was", async () => {
  const app = await loadApp({ meta: STAMPED, serviceWorker: { controlled: true } });
  app.setFetch(rejected);
  assert.deepEqual(await fetchCore(app), { kept: false, reloads: 1 });
  assert.equal(skipped(app), true);
  assert.equal(app.localStorage.getItem("rust-core"), null, "not turned off: the next visit asks again");
  // The reloaded page, in the same session.
  const again = await loadApp({ meta: STAMPED, sessionStorageSeed: { "rust-core-skip": "1" } });
  assert.equal(again.runIn("CORE_DIR"), "");
  assert.equal(has(again, "nim-core-on"), true);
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

test("a Rust core this browser cannot compile goes back to the Nim core; a refused one does not", async () => {
  const fail = (app, e) => app.runIn(`coreFailed(${e}, () => {})`);
  const app = await loadApp({ meta: STAMPED });
  fail(app, 'new WebAssembly.CompileError("unknown opcode")');
  assert.equal(app.state.reloads, 1);
  assert.equal(skipped(app), true);
  assert.equal(app.localStorage.getItem("rust-core"), null, "the next visit asks again");
  const nim = await loadApp({ meta: STAMPED, localStorageSeed: NIM });
  fail(nim, 'new WebAssembly.CompileError("unknown opcode")');
  assert.equal(nim.state.reloads, 0, "no other core to go to");
  // A policy that refuses all wasm refuses the Nim core too (csp.e2e).
  const refused = await loadApp({ meta: STAMPED });
  fail(refused, 'new WebAssembly.CompileError("Refused to compile: unsafe-eval")');
  assert.equal(refused.state.reloads, 0);
  const linked = await loadApp({ meta: STAMPED });
  fail(linked, 'new WebAssembly.LinkError("import")');
  assert.equal(linked.state.reloads, 0, "a mismatched pair is the update's to fix");
});
