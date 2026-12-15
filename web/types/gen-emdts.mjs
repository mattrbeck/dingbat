#!/usr/bin/env node
// Generates web/types/em.d.ts — ambient type declarations for the wasm/JS
// boundary — from the `pub extern "C" fn`s of rust/crates/dingbat-em/src/lib.rs
// that rust/web-em/em.exports lists (what em.js wires onto Module).
// Emscripten exposes each as `Module._<name>`; every parameter and return
// type at that boundary is a 32-bit integer / pointer / float scalar, i.e.
// `number` on the JS side (char pointers too: use Module.ccall to pass JS
// strings).
//
// Usage:
//   node web/types/gen-emdts.mjs           # rewrite web/types/em.d.ts
//   node web/types/gen-emdts.mjs --check   # exit 1 if em.d.ts is stale
//
// No dependencies; deterministic output (declarations in lib.rs order).

import { readFileSync, writeFileSync } from "node:fs";
import { fileURLToPath } from "node:url";
import { dirname, join } from "node:path";

const here = dirname(fileURLToPath(import.meta.url));
const repo = join(here, "..", "..");
const libPath = join(repo, "rust", "crates", "dingbat-em", "src", "lib.rs");
const exportsPath = join(repo, "rust", "web-em", "em.exports");
const outPath = join(here, "em.d.ts");

const lib = readFileSync(libPath, "utf8");
// The header declares the runtime's own (_malloc, _free); _main is em.js's.
const listed = new Set(readFileSync(exportsPath, "utf8").split(/\s+/).filter(Boolean));
const skipped = new Set(["_main", "_malloc", "_free"]);

// Rust scalar type -> JS-boundary type. Everything crossing the wasm ABI is a
// number (pointers included). Unknown types are an error so new signatures
// get reviewed rather than silently mistyped.
const TYPE_MAP = {
  c_int: "number",
  c_uint: "number",
  i32: "number",
  u32: "number",
  usize: "number",
  f32: "number",
  f64: "number",
};

function mapType(rustType, ctx) {
  const t = rustType.replace(/\s+/g, " ").trim();
  if (/^\*(mut|const) /.test(t)) return "number";
  const js = TYPE_MAP[t];
  if (!js) {
    console.error(`gen-emdts: unmapped Rust type "${t}" in ${ctx}`);
    process.exit(2);
  }
  return js;
}

// `pub [unsafe] extern "C" fn name(params) [-> ret] {`: params may span
// lines but hold no parentheses.
const fnRe = /pub\s+(?:unsafe\s+)?extern\s+"C"\s+fn\s+([A-Za-z_][A-Za-z0-9_]*)\s*\(([^)]*)\)\s*(?:->\s*([^{]+?))?\s*\{/g;

const decls = [];
const found = new Set();
let m;
while ((m = fnRe.exec(lib)) !== null) {
  const [, name, rawParams, rawRet] = m;
  if (!listed.has("_" + name) || skipped.has("_" + name)) continue;
  found.add("_" + name);
  const params = rawParams.split(",").map((p) => p.trim()).filter(Boolean).map((p) => {
    const i = p.indexOf(":");
    if (i < 0) {
      console.error(`gen-emdts: cannot parse params of fn ${name}`);
      process.exit(2);
    }
    return `${p.slice(0, i).trim().replace(/^_/, "")}: ${mapType(p.slice(i + 1), `fn ${name}`)}`;
  });
  const ret = rawRet ? mapType(rawRet, `fn ${name} return`) : "void";
  decls.push(`  _${name}?(${params.join(", ")}): ${ret};`);
}

const missing = [...listed].filter((n) => !skipped.has(n) && !found.has(n));
if (missing.length) {
  console.error(`gen-emdts: em.exports lists ${missing.join(", ")}, which lib.rs does not define`);
  process.exit(2);
}

const header = `// GENERATED FILE — do not edit by hand.
// Produced by: node web/types/gen-emdts.mjs
// Source of truth: rust/crates/dingbat-em/src/lib.rs, the functions
// rust/web-em/em.exports lists.
// CI runs \`node web/types/gen-emdts.mjs --check\` to keep this in sync.

/**
 * The emscripten Module object for the non-modularized em.js build.
 * Wasm exports appear as optional \`_name\` members: they exist only after the
 * runtime has initialized, which is why the app code guards on them.
 * All boundary values are numbers (pointers/ints/floats); string parameters
 * are char pointers when called directly — use ccall to pass JS strings.
 */
interface EmscriptenModule {
  // --- emscripten runtime members used by the front-end ---
  memory?: WebAssembly.Memory;
  HEAPU8?: Uint8Array;
  calledRun?: boolean;
  printErr?: (text: string) => void;
  onRuntimeInitialized?: () => void | Promise<void>;
  instantiateWasm?(
    imports: WebAssembly.Imports,
    successCallback: (instance: WebAssembly.Instance, module: WebAssembly.Module) => void
  ): object;
  ccall?(
    name: string,
    returnType: string | null,
    argTypes: string[],
    args: unknown[]
  ): any;
  cwrap?(name: string, returnType: string | null, argTypes: string[]): Function;
  UTF8ToString?(ptr: number): string;
  _malloc?(size: number): number;
  _free?(ptr: number): void;

  // --- wasm exports generated from rust/crates/dingbat-em/src/lib.rs ---
`;

const footer = `}

declare var Module: EmscriptenModule;

/** Emscripten's in-memory filesystem (global in the non-modularized build). */
declare var FS: {
  open(path: string, flags: string): object;
  write(stream: object, buf: Uint8Array, offset: number, length: number, position?: number): number;
  close(stream: object): void;
  readFile(path: string): Uint8Array;
  unlink(path: string): void;
  stat(path: string): { mtime: Date | number; size: number };
};
`;

const output = header + decls.join("\n") + "\n" + footer;

if (process.argv.includes("--check")) {
  let current = "";
  try {
    current = readFileSync(outPath, "utf8");
  } catch {
    console.error("gen-emdts: web/types/em.d.ts is missing — run: node web/types/gen-emdts.mjs");
    process.exit(1);
  }
  if (current !== output) {
    console.error(
      "gen-emdts: web/types/em.d.ts is stale (the core's exports changed) — run: node web/types/gen-emdts.mjs"
    );
    process.exit(1);
  }
  console.log(`gen-emdts: em.d.ts up to date (${decls.length} exports)`);
} else {
  writeFileSync(outPath, output);
  console.log(`gen-emdts: wrote em.d.ts (${decls.length} exports)`);
}
