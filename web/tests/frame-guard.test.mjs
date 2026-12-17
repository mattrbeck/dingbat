// Framed by another site, the app does not start and offers itself at top
// level (GitHub Pages cannot send frame-ancestors). Framed by its own origin
// (web/lattest.html), it starts as usual.

import test from "node:test";
import assert from "node:assert/strict";
import { loadApp, eq } from "./helpers.mjs";

const topWindow = (location) => {
  const w = { location };
  w.parent = w;
  w.top = w;
  return w;
};

test("framed by another site: only an Open dingbat link", async () => {
  // A cross-origin window's location cannot be read.
  const other = topWindow(null);
  Object.defineProperty(other, "location", { get() { throw new Error("SecurityError"); } });
  const e = await loadApp({ frameParent: other }).then(() => null, (err) => err);
  assert.ok(e, "the app did not start");
  assert.match(e.message, /framed by another site/);
  const kids = e.document.body.children;
  eq(kids.length, 1);
  eq(kids[0].tagName, "A");
  eq(kids[0].textContent, "Open dingbat");
  eq(kids[0].target, "_blank");
});

test("framed by its own origin: the app starts", async () => {
  // The sandbox's own location has no origin; a same-origin parent matches it.
  const app = await loadApp({ frameParent: topWindow({ origin: undefined }) });
  assert.ok(app.api.openDB, "booted");
});
