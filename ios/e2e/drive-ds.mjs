// DS games on Drive, from the iOS app in a headless simulator (web the same:
// web/tests/sync-ds.test.mjs). A fresh install holding a DS game sends its
// files and its library entry; another, holding the same game with a save of
// its own that never reached Drive, takes Drive's and keeps its own aside.
// The ROM is made-up bytes, never run. Nothing leaves the machine.
//
//   node ios/e2e/drive-ds.mjs <Dingbat.app (Debug)> [simulator udid]
//
// MB=<size> sets the ROM's size (default 128).

import { createServer } from "node:http";
import { execFileSync } from "node:child_process";
import { readFileSync, writeFileSync, mkdirSync, existsSync } from "node:fs";
import { randomBytes } from "node:crypto";
import { join } from "node:path";
import assert from "node:assert/strict";
import { makeDrive } from "../../web/e2e/fakedrive.mjs";

const APP = process.argv[2];
const UDID = process.argv[3] || process.env.SIMDEV || "20B3E400-B140-4C0D-A981-A87BDBEDAEF9";
const BUNDLE = "com.mattrb.dingbat";
const GAME = "Sync Test.nds";
if (!APP) { console.error("usage: node ios/e2e/drive-ds.mjs <Dingbat.app> [udid]"); process.exit(2); }

const sleep = (ms) => new Promise((r) => setTimeout(r, ms));
const simctl = (...a) => execFileSync("xcrun", ["simctl", ...a], { encoding: "utf8" });
const trySimctl = (...a) => { try { return simctl(...a); } catch { return ""; } };
const until = async (what, fn, ms = 60000) => {
  for (const end = Date.now() + ms; ;) {
    const v = fn();
    if (v) return v;
    if (Date.now() > end) throw new Error("timed out waiting for " + what);
    await sleep(500);
  }
};

const drive = makeDrive();
const server = createServer(async (req, res) => {
  const chunks = [];
  for await (const c of req) chunks.push(c);
  const body = Buffer.concat(chunks);
  const [, host, ...rest] = req.url.split("/");
  await drive.handle({
    request: () => ({ url: () => "https://" + host + "/" + rest.join("/"), method: () => req.method,
                      postDataBuffer: () => body, headers: () => req.headers }),
    fulfill: async ({ status = 200, contentType, body: b, headers = {} }) => {
      res.writeHead(status, { "Content-Type": contentType || "application/octet-stream", ...headers });
      res.end(b);
    },
    abort: async () => { res.writeHead(502); res.end(); },
  }, "ios");
});
await new Promise((r) => server.listen(0, "127.0.0.1", r));
const base = `http://127.0.0.1:${server.address().port}`;

const rom = randomBytes(Number(process.env.MB || 128) << 20);
// A fresh install holding the game and `save`, launched signed in.
const install = (save) => {
  trySimctl("terminate", UDID, BUNDLE);
  trySimctl("uninstall", UDID, BUNDLE);
  simctl("install", UDID, APP);
  const data = simctl("get_app_container", UDID, BUNDLE, "data").trim();
  const dir = join(data, "Library/Application Support/dingbat/games", GAME);
  mkdirSync(join(data, "Documents/roms"), { recursive: true });
  mkdirSync(dir, { recursive: true });
  writeFileSync(join(data, "Documents/roms", GAME), rom);
  writeFileSync(join(dir, "rom.sav"), save);
  simctl("launch", UDID, BUNDLE, "-audio.muted", "YES", "-dsBeta", "YES", "-drive-stub", base);
  return dir;
};

let failed = false;
try {
  trySimctl("boot", UDID);
  simctl("bootstatus", UDID);
  const first = Buffer.from([1, 1, 1, 1]), second = Buffer.from([2, 2, 2, 2]);

  install(first);
  await until("the ROM on Drive", () => drive.get("rom:" + GAME)?.bytes?.length === rom.length);
  assert.ok(Buffer.from(drive.get("rom:" + GAME).bytes).equals(rom), "the ROM, byte for byte");
  assert.ok(Buffer.from(drive.get("save:" + GAME).bytes).equals(first), "and its save");
  await until("the game in Drive's library", () => {
    const lib = drive.get("library");
    return lib && JSON.parse(Buffer.from(lib.bytes).toString()).recents.some((r) => r.name === GAME);
  });
  console.log("ok   a DS game's files and library entry go up");

  const dir = install(second);
  const kept = await until("the replaced save kept aside", () =>
    existsSync(join(dir, "oldsave.json")) && JSON.parse(readFileSync(join(dir, "oldsave.json"), "utf8")));
  await sleep(3000);
  assert.ok(readFileSync(join(dir, "rom.sav")).equals(first), "Drive's save is the game's");
  assert.ok(Buffer.from(kept.data, "base64").equals(second), "this device's is kept");
  assert.equal(kept.why, "replaced");
  assert.ok(Buffer.from(drive.get("save:" + GAME).bytes).equals(first), "Drive's is untouched");
  console.log("ok   a save Drive never had is kept when Drive's replaces it");
} catch (e) {
  failed = true;
  console.error("FAIL " + e.message);
  console.error(JSON.stringify(drive.log.slice(-15)));
} finally {
  trySimctl("terminate", UDID, BUNDLE);
  trySimctl("shutdown", UDID);
  server.close();
}
process.exit(failed ? 1 : 0);
