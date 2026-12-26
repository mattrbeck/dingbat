// web/privacy.html, the policy as a page of its own: web/privacy.md's text in
// the markup, so it reads with no script (a crawler's view of dingbat.gg/privacy).
// `node tools/privacy-page.mjs` rewrites it; `--check` fails when it is not
// what privacy.md gives. The markdown is Settings > Privacy's (settings.js prose).
import { readFileSync, writeFileSync } from "node:fs";
import { fileURLToPath } from "node:url";
import { dirname, join } from "node:path";

const WEB = join(dirname(fileURLToPath(import.meta.url)), "..", "web");

const esc = (s) => s.replace(/&/g, "&amp;").replace(/</g, "&lt;").replace(/>/g, "&gt;").replace(/"/g, "&quot;");

const inline = (text) => text.split(/(\*\*.+?\*\*|`.+?`|\[.+?\]\(https:[^)]+\))/).map((part) => {
  const link = /^\[(.+)\]\((.+)\)$/.exec(part);
  if (link) return `<a href="${esc(link[2])}">${esc(link[1])}</a>`;
  if (part.startsWith("**")) return `<strong>${esc(part.slice(2, -2))}</strong>`;
  if (part.startsWith("`")) return `<code>${esc(part.slice(1, -1))}</code>`;
  return esc(part);
}).join("");

const body = (md) => md.replace(/^# .*\n/, "").trim().split(/\n{2,}/).map((block) => {
  if (block.startsWith("## ")) return `<h2>${esc(block.slice(3))}</h2>`;
  if (block.startsWith("- ")) {
    return "<ul>\n" + block.split("\n").map((line) => `<li>${inline(line.slice(2))}</li>`).join("\n") + "\n</ul>";
  }
  return `<p>${inline(block)}</p>`;
}).join("\n");

export const render = (md) => `<!doctype html>
<html lang="en">
<head>
<meta charset="utf-8">
<meta name="viewport" content="width=device-width, initial-scale=1">
<meta name="color-scheme" content="dark light">
<title>dingbat · Privacy</title>
<meta name="description" content="What dingbat keeps on your device, what it sends, and what it never collects.">
<link rel="icon" type="image/png" href="favicon-96x96.png" sizes="96x96">
<link rel="icon" type="image/svg+xml" href="favicon.svg">
<style>
:root { --bg: #0e0a16; --text: #efeaf8; --dim: #a89cc4; --accent: #b79cff; --line: rgba(255, 255, 255, 0.1); }
@media (prefers-color-scheme: light) {
  :root { --bg: #e2e4ea; --text: #1d2433; --dim: #4d576d; --accent: #9c5400; --line: rgba(24, 32, 52, 0.16); }
}
html { -webkit-text-size-adjust: 100%; text-size-adjust: 100%; }
body { margin: 0; background: var(--bg); color: var(--text); font: 16px/1.55 "Segoe UI", system-ui, -apple-system, BlinkMacSystemFont, Roboto, Helvetica, Arial, sans-serif; overflow-wrap: anywhere; }
main { max-width: 640px; margin: 0 auto; padding: 18px 20px 64px; }
header a { display: inline-flex; align-items: center; gap: 10px; min-height: 44px; color: var(--text); font-weight: 700; text-decoration: none; }
h1 { margin: 20px 0 4px; font-size: 28px; }
h1 + p { margin-top: 0; color: var(--dim); }
h2 { margin: 30px 0 0; padding-top: 22px; border-top: 1px solid var(--line); font-size: 18px; }
p, ul { margin: 12px 0 0; }
ul { padding-left: 20px; }
li + li { margin-top: 6px; }
a { color: var(--accent); }
code { font: 0.9em ui-monospace, "SF Mono", Menlo, Consolas, monospace; }
</style>
</head>
<body>
<main>
<header><a href="./"><img src="logo.svg" alt="" width="44" height="20">dingbat</a></header>
<h1>${esc(/^# (.*)\n/.exec(md)[1])}</h1>
${body(md)}
</main>
</body>
</html>
`;

if (process.argv[1] === fileURLToPath(import.meta.url)) {
  const want = render(readFileSync(join(WEB, "privacy.md"), "utf8"));
  const file = join(WEB, "privacy.html");
  if (!process.argv.includes("--check")) writeFileSync(file, want);
  else if (readFileSync(file, "utf8") !== want) {
    console.error("web/privacy.html is not what web/privacy.md gives: run node tools/privacy-page.mjs");
    process.exit(1);
  }
}
