// web/privacy.html from PRIVACY.md, which the iOS app shows as its own page.
// `node tools/privacy.mjs` writes it; web/tests/privacy.test.mjs fails when
// the page is not what the text makes.
import { readFileSync, writeFileSync } from "node:fs";
import { fileURLToPath } from "node:url";
import { dirname, join } from "node:path";
import { metaTag } from "./csp.mjs";

const ROOT = join(dirname(fileURLToPath(import.meta.url)), "..");
const escape = (s) => s.replace(/&/g, "&amp;").replace(/</g, "&lt;").replace(/>/g, "&gt;");
const inline = (s) => escape(s)
  .replace(/\*\*(.+?)\*\*/g, "<strong>$1</strong>")
  .replace(/`(.+?)`/g, "<code>$1</code>")
  .replace(/\[(.+?)\]\((https:[^)"]+)\)/g, '<a href="$2">$1</a>');

// Blocks, a blank line between: "# ", "## ", a "- " list, or a paragraph.
// The first paragraph is the date line.
const body = (md) => {
  let dated = false;
  return md.trim().split(/\n{2,}/).map((block) => {
    if (block.startsWith("## ")) return `<h2>${inline(block.slice(3))}</h2>`;
    if (block.startsWith("# ")) return `<h1>${inline(block.slice(2))}</h1>`;
    if (block.startsWith("- "))
      return `<ul>\n${block.split("\n").map((l) => `<li>${inline(l.slice(2))}</li>`).join("\n")}\n</ul>`;
    const dim = dated ? "" : ' class="dim"';
    dated = true;
    return `<p${dim}>${inline(block)}</p>`;
  }).join("\n");
};

export const privacyPage = (md) => {
  const page = `<!doctype html>
<html lang="en">
<head>
<meta charset="utf-8">
<meta name="viewport" content="width=device-width, initial-scale=1, viewport-fit=cover">
<meta http-equiv="Content-Security-Policy" content="" />
<meta name="description" content="What dingbat keeps on your device and what leaves it.">
<link rel="icon" type="image/svg+xml" href="favicon.svg">
<title>dingbat · Privacy</title>
<script>
// The theme picked in the app (index.html does the same before its paint).
try {
  var t = localStorage.getItem("dingbat_theme") || "night";
  if (t !== "amber") document.documentElement.setAttribute("data-theme", t === "emerald" ? "kiwi" : t);
} catch (e) {}
</script>
<link rel="stylesheet" href="styles.css">
<style>
  /* styles.css is here for the themes' colours; its body is a fixed stage. */
  html, body { height: auto; }
  body { position: static; display: block; overflow: visible; touch-action: auto; font-size: 16px; line-height: 1.55; }
  main {
    max-width: 680px; margin: 0 auto;
    padding: max(28px, env(safe-area-inset-top)) max(20px, env(safe-area-inset-right)) 64px max(20px, env(safe-area-inset-left));
  }
  main, main * { user-select: text; -webkit-user-select: text; }
  .back { display: inline-flex; align-items: center; gap: 10px; min-height: 44px; color: inherit; font-size: 20px; font-weight: 700; text-decoration: none; }
  .back img { width: 64px; height: auto; image-rendering: pixelated; }
  h1 { font-size: 28px; line-height: 1.2; margin: 20px 0 4px; }
  h2 { font-size: 18px; line-height: 1.3; margin: 32px 0 8px; }
  p { margin: 0 0 12px; }
  ul { margin: 0 0 12px; padding-left: 20px; }
  li { margin: 6px 0; }
  a { color: inherit; text-decoration-color: var(--accent); text-underline-offset: 3px; overflow-wrap: anywhere; }
  code { font-family: var(--font-mono); font-size: 0.9em; overflow-wrap: anywhere; }
  .dim { color: var(--text-dim); font-size: 14px; }
</style>
</head>
<body>
<!-- Written by tools/privacy.mjs from PRIVACY.md. -->
<main>
<a class="back" href="./"><img src="logo.svg" alt="">dingbat</a>
${body(md)}
</main>
</body>
</html>
`;
  return page.replace('<meta http-equiv="Content-Security-Policy" content="" />', () => metaTag(page, "privacy.html"));
};

export const source = () => readFileSync(join(ROOT, "PRIVACY.md"), "utf8");

if (process.argv[1] === fileURLToPath(import.meta.url))
  writeFileSync(join(ROOT, "web", "privacy.html"), privacyPage(source()));
