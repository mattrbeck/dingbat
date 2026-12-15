// web/privacy.html is what tools/privacy.mjs makes of PRIVACY.md (the text the
// iOS app shows): an edit to either alone is caught.
import { test } from "node:test";
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { privacyPage, source } from "../../tools/privacy.mjs";
import { problem } from "../../tools/csp.mjs";

const html = readFileSync(new URL("../privacy.html", import.meta.url), "utf8");

test("privacy.html is PRIVACY.md's page", () => {
  assert.ok(html === privacyPage(source()), "run node tools/privacy.mjs");
  assert.equal(problem(html, "privacy.html"), null);
});

test("no markdown is left in the page", () => {
  const text = html.slice(html.indexOf("<main>")).replace(/<[^>]+>/g, "");
  assert.doesNotMatch(text, /\*\*|`|\]\(|^#|^- /m);
});
