// Which Lean models no longer describe the code they model.
//
// The proofs in formal/ are about models, and nothing in `lake build` reads
// the JS or the Rust: a change to loadRom leaves WebState/GameLifecycle.lean
// proving things about code that no longer exists. The models are an audit's snapshot, not a
// contract every commit keeps (the regression tests in web/tests/ are that),
// so this is not a CI gate: run it when starting the next audit, and it says
// which machines changed since the last one and need modelling again. Each
// model names what it models, one line per file:
//
//   -- @models web/index.js: loadRom launchRom on:visibilitychange
//   -- @models rust/crates/dingbat-desktop/src/app_load.rs: load_rom process_pending_state
//
// In a .js file a name is a top-level `const`/`let`/`function` declaration,
// or `on:<event>` for every top-level `x.addEventListener("<event>", ...)`
// together. In a .rs file it is an `fn`, `const`, `static`, `struct`, `enum`,
// `union`, `trait`, `type` or `macro_rules!` item, at top level or inside an
// `impl`, `mod`, `trait` or `extern` block (methods count; a function nested
// in a function does not), from its first token after any attributes to its
// closing brace or `;`. Items sharing a name (two impls' `render`) count
// together. This script hashes each one's tokens
// (comments and whitespace do not count, so rewording a comment never trips
// it) and compares with anchors.json, keyed by the model's path under formal/
// (`WebState/RunPause`, `DesktopState/NetLink`).
//
//   node tools/formal/anchors.mjs                  list the stale models (exit 1 if any)
//   node tools/formal/anchors.mjs --update         stamp every model, once they match the code again
//   node tools/formal/anchors.mjs --update M ...   stamp only these (`DesktopState/NetLink`, or a
//                                            whole directory: `DesktopState`)
//
// Needs web/node_modules (typescript, already a devDependency for tsc).

import fs from "node:fs";
import path from "node:path";
import crypto from "node:crypto";
import { createRequire } from "node:module";
import { fileURLToPath } from "node:url";

const here = path.dirname(fileURLToPath(import.meta.url));
const root = path.resolve(here, "../..");
const ts = createRequire(path.join(root, "web/package.json"))("typescript");
const anchorsFile = path.join(here, "anchors.json");

// Token stream of a node, trivia skipped: the hash moves only with code.
const tokenHash = (text) => {
  const sc = ts.createScanner(ts.ScriptTarget.Latest, /*skipTrivia*/ true,
                              ts.LanguageVariant.Standard, text);
  const h = crypto.createHash("sha256");
  for (let k = sc.scan(); k !== ts.SyntaxKind.EndOfFileToken; k = sc.scan()) {
    h.update(sc.getTokenText());
    h.update("\u0000");
  }
  return h.digest("hex").slice(0, 16);
};

// Rust has no scanner in node_modules. This one drops comments (`//` and
// nestable `/* */`) and whitespace, and keeps string, raw string, byte and
// char literals whole, telling 'x' from a lifetime 'a. Each token is
// [text, start, end].
const rsTokens = (text) => {
  const out = [];
  const n = text.length;
  let i = 0;
  const strEnd = (j, raw, hashes) => {  // j: just past the opening quote
    if (raw) {
      const close = '"' + "#".repeat(hashes);
      const k = text.indexOf(close, j);
      return k < 0 ? n : k + close.length;
    }
    while (j < n && text[j] !== '"') j += text[j] === "\\" ? 2 : 1;
    return j + 1;
  };
  while (i < n) {
    const c = text[i];
    let e;
    if (c === "/" && text[i + 1] === "/") {
      while (i < n && text[i] !== "\n") i++;
      continue;
    } else if (c === "/" && text[i + 1] === "*") {
      let depth = 0;
      while (i < n) {
        if (text[i] === "/" && text[i + 1] === "*") { depth++; i += 2; }
        else if (text[i] === "*" && text[i + 1] === "/") { depth--; i += 2; if (depth === 0) break; }
        else i++;
      }
      continue;
    } else if (/\s/.test(c)) {
      i++;
      continue;
    } else if (c === '"') {
      e = strEnd(i + 1, false, 0);
    } else if (c === "'") {
      const m = /^'(?:\\(?:u\{[0-9A-Fa-f_]*\}|x[0-9A-Fa-f]{2}|.)|[^\\'\n])'/u.exec(text.slice(i, i + 16));
      e = m ? i + m[0].length : i + 1 + /^[A-Za-z0-9_]*/.exec(text.slice(i + 1, i + 64))[0].length;
    } else {
      const lit = /^(?:b|c)?(r)(#*)"|^(?:b|c)"|^b'/.exec(text.slice(i, i + 260));
      if (lit && lit[0] === "b'") {
        const m = /^b'(?:\\(?:x[0-9A-Fa-f]{2}|.)|[^\\'])'/.exec(text.slice(i, i + 8));
        e = i + (m ? m[0].length : 2);
      } else if (lit) {
        e = strEnd(i + lit[0].length, !!lit[1], lit[2] ? lit[2].length : 0);
      } else {
        const m = /^(?:r#[A-Za-z_][A-Za-z0-9_]*|[A-Za-z_][A-Za-z0-9_]*|[0-9][A-Za-z0-9_]*(?:\.[0-9][A-Za-z0-9_]*)?|.)/su.exec(text.slice(i, i + 64));
        e = i + m[0].length;
      }
    }
    out.push([text.slice(i, e), i, e]);
    i = e;
  }
  return out;
};

const rsHash = (text) => {
  const h = crypto.createHash("sha256");
  for (const [t] of rsTokens(text)) { h.update(t); h.update("\u0000"); }
  return h.digest("hex").slice(0, 16);
};

const OPEN = { "(": ")", "[": "]", "{": "}" };
const QUALIFIERS = new Set(["pub", "const", "unsafe", "async", "extern", "default"]);
const ITEM_KEYS = new Set(["fn", "const", "static", "struct", "enum", "union", "type", "trait"]);

// name -> [source text, ...] for one Rust file's items, at top level and in
// `impl`/`mod`/`trait`/`extern` blocks. An item runs from its first token
// after any attributes to its closing brace or `;`.
const rsDeclsOf = (src) => {
  const toks = rsTokens(src);
  const tx = (k) => (k < toks.length ? toks[k][0] : "");
  const match = new Array(toks.length).fill(-1);
  const stack = [];
  toks.forEach(([t], k) => {
    if (OPEN[t]) stack.push(k);
    else if (t === ")" || t === "]" || t === "}") { const o = stack.pop(); if (o !== undefined) match[o] = k; }
  });
  for (const o of stack) match[o] = toks.length - 1;
  const out = new Map();
  const add = (name, a, b) => {
    name = name.replace(/^r#/, "");
    if (!out.has(name)) out.set(name, []);
    out.get(name).push(src.slice(toks[a][1], toks[b][2]));
  };
  // First `{` or `;` at depth 0 from k, skipping () and [] groups (and {}
  // groups too when `braces` is false, as in a const's value).
  const scanTo = (k, end, braces) => {
    while (k < end) {
      const t = tx(k);
      if (t === ";" || (t === "{" && braces)) return k;
      if (OPEN[t]) k = match[k] + 1; else k++;
    }
    return end;
  };
  const block = (k, end) => {
    while (k < end) {
      if (tx(k) === "#") {  // attribute: #[..] or #![..]
        k += tx(k + 1) === "!" ? 1 : 0;
        if (tx(k + 1) === "[") { k = match[k + 1] + 1; continue; }
      }
      const first = k;
      let isConst = false;
      while (QUALIFIERS.has(tx(k))) {
        const t = tx(k);
        if (t === "const" && !["fn", "unsafe", "async", "extern"].includes(tx(k + 1))) break;
        k++;
        if (t === "pub" && tx(k) === "(") k = match[k] + 1;
        if (t === "extern" && tx(k)[0] === '"') k++;
        if (t === "extern" && (tx(k) === "{" || tx(k) === "crate")) break;
      }
      const kw = tx(k);
      if (kw === "{" && k > first) {  // extern "C" { ... }
        block(k + 1, match[k]);
        k = match[k] + 1;
      } else if (kw === "impl" || kw === "mod") {
        const b = scanTo(k + 1, end, true);
        if (tx(b) === "{") block(b + 1, match[b]);
        k = tx(b) === "{" ? match[b] + 1 : b + 1;
      } else if (kw === "macro_rules" && tx(k + 1) === "!") {
        const g = k + 3;
        let last = OPEN[tx(g)] ? match[g] : g;
        if (tx(g) !== "{" && tx(last + 1) === ";") last++;
        add(tx(k + 2), first, last);
        k = last + 1;
      } else if (ITEM_KEYS.has(kw)) {
        const name = kw === "static" && tx(k + 1) === "mut" ? tx(k + 2) : tx(k + 1);
        const valued = kw === "const" || kw === "static" || kw === "type";
        let b = scanTo(k + 1, end, !valued);
        if (tx(b) === "{") {
          if (kw === "trait") block(b + 1, match[b]);
          b = match[b];
        }
        add(name, first, b);
        k = b + 1;
      } else if (/^[A-Za-z_]/.test(kw) && tx(k + 1) === "!" && OPEN[tx(k + 2)]) {
        k = match[k + 2] + 1;  // an item macro call: thread_local! { .. }
        if (tx(k) === ";") k++;
      } else {
        const b = scanTo(k, end, true);
        k = tx(b) === "{" ? match[b] + 1 : b + 1;
      }
    }
  };
  block(0, toks.length);
  return out;
};

const declsCache = new Map();
// name -> [source text, ...] for one file's top-level declarations.
const declsOf = (file) => {
  if (declsCache.has(file)) return declsCache.get(file);
  const src = fs.readFileSync(path.join(root, file), "utf8");
  if (file.endsWith(".rs")) {
    const out = rsDeclsOf(src);
    declsCache.set(file, out);
    return out;
  }
  const sf = ts.createSourceFile(file, src, ts.ScriptTarget.Latest, true);
  const out = new Map();
  const add = (name, node) => {
    if (!out.has(name)) out.set(name, []);
    out.get(name).push(node.getText(sf));
  };
  for (const st of sf.statements) {
    if (ts.isVariableStatement(st)) {
      for (const d of st.declarationList.declarations)
        if (ts.isIdentifier(d.name)) add(d.name.text, d);
    } else if (ts.isFunctionDeclaration(st) && st.name) {
      add(st.name.text, st);
    } else if (ts.isExpressionStatement(st) && ts.isCallExpression(st.expression)) {
      const c = st.expression;
      if (ts.isPropertyAccessExpression(c.expression) &&
          c.expression.name.text === "addEventListener" &&
          c.arguments[0] && ts.isStringLiteral(c.arguments[0])) {
        add("on:" + c.arguments[0].text, st);
      }
    }
  }
  declsCache.set(file, out);
  return out;
};

const MODEL_DIRS = ["WebState", "DesktopState"];

// { "Dir/Model": { "file#name": hash } } from every `-- @models` line.
const current = () => {
  const res = {};
  const missing = [];
  const files = MODEL_DIRS.flatMap((d) => !fs.existsSync(path.join(here, d)) ? [] :
    fs.readdirSync(path.join(here, d)).filter((f) => f.endsWith(".lean")).sort().map((f) => `${d}/${f}`));
  for (const f of files) {
    const model = f.replace(/\.lean$/, "");
    const lines = fs.readFileSync(path.join(here, f), "utf8").split("\n");
    for (const line of lines) {
      const m = /^-- @models (\S+): (.+)$/.exec(line.trim());
      if (!m) continue;
      const [, file, names] = m;
      const decls = declsOf(file);
      for (const name of names.trim().split(/\s+/)) {
        const texts = decls.get(name);
        if (!texts) { missing.push(`${model}: ${file} has no top-level ${name}`); continue; }
        const hash = file.endsWith(".rs") ? rsHash : tokenHash;
        (res[model] ??= {})[`${file}#${name}`] = hash(texts.join("\n"));
      }
    }
  }
  return { res, missing };
};

const { res, missing } = current();
const stamped = JSON.parse(fs.readFileSync(anchorsFile, "utf8"));
const upd = process.argv.indexOf("--update");
if (upd >= 0) {
  const only = process.argv.slice(upd + 1);
  const picked = (m) => only.length === 0 || only.some((o) => m === o || m.startsWith(o + "/"));
  const bad = missing.filter((x) => picked(x.split(":")[0]));
  if (bad.length) {
    console.error("cannot stamp; anchors name code that does not exist:\n  " + bad.join("\n  "));
    process.exit(1);
  }
  const out = {};
  for (const m of [...new Set([...Object.keys(stamped), ...Object.keys(res)])].sort()) {
    const v = picked(m) ? res[m] : stamped[m];
    if (v) out[m] = v;
  }
  fs.writeFileSync(anchorsFile, JSON.stringify(out, null, 2) + "\n");
  const n = Object.values(out).reduce((a, m) => a + Object.keys(m).length, 0);
  console.log(`anchors.json: ${n} anchors across ${Object.keys(out).length} models`);
  process.exit(0);
}

const stale = new Map();
const note = (model, why) => { if (!stale.has(model)) stale.set(model, []); stale.get(model).push(why); };
for (const m of missing) note(m.split(":")[0], m.slice(m.indexOf(":") + 2));
for (const model of new Set([...Object.keys(res), ...Object.keys(stamped)])) {
  const now = res[model] || {}, then = stamped[model] || {};
  for (const k of new Set([...Object.keys(now), ...Object.keys(then)])) {
    if (!(k in then)) note(model, `${k} is new (not stamped)`);
    else if (!(k in now)) { if (!missing.some((x) => x.startsWith(model))) note(model, `${k} no longer listed`); }
    else if (now[k] !== then[k]) note(model, `${k} changed`);
  }
}
if (stale.size) {
  console.error("Lean models out of date with the code they model:");
  for (const [model, why] of stale) console.error(`  tools/formal/${model}.lean\n    - ${why.join("\n    - ")}`);
  console.error("Model those machines again from the current code (tools/formal/README.md), then\n" +
                "run: node tools/formal/anchors.mjs --update <model>");
  process.exit(1);
}
console.log(`anchors: ${Object.keys(res).length} models match the code they model`);
