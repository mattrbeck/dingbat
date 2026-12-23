// Two games of one name, and the boot's ring, on the iOS app in a headless
// simulator against a fake Drive (web/e2e/fakedrive.mjs); the web's fixes of
// 2026-12-16 (tools/formal/FINDINGS.md, "Fixed (2026-12-16)"), and a game
// added here that the account has too. Nothing leaves the machine, and the
// app runs muted.
//
//   node ios/e2e/drive-clash.mjs <Dingbat.app (Debug)> [simulator udid]
//
// Cases:
//   rename   Drive renamed "Game" to "Better" on another device; this one
//            holds a different "Game" Drive never had. It moves aside with
//            its own save, and Drive's Better keeps its own.
//   keep     Keep both answered after another file took the name it offered:
//            the file goes under a name still free.
//   handoff  A game in memory whose name Drive holds another game by: no
//            hand-off of that game's save is offered.
//   ring     Two quiet pulls queued while the boot's tokeninfo is out: the
//            boot's ring comes down once they are done.
//   added    The file of a game only on Drive, here and saved in while it is
//            played: offered Drive's save once, not sent over it; closed,
//            Drive's lands and this one is kept.
//   first    Renamed before its first sync: Drive's game keeps its name and
//            its save.
//   away     Moving aside, a different "Game" passes over a "(2)" deleted
//            here before Drive heard of it.
//   reset    A reset of a different "Pocket", in memory and so not moved
//            aside yet, leaves Drive's save.
// CASES=rename,keep runs only those.

import { createServer } from "node:http";
import { execFileSync } from "node:child_process";
import { readFileSync, writeFileSync, mkdirSync, existsSync, readdirSync, rmSync, utimesSync } from "node:fs";
import { join } from "node:path";
import assert from "node:assert/strict";
import { makeDrive } from "../../web/e2e/fakedrive.mjs";
import { streamAppLog } from "./applog.mjs";

const APP = process.argv[2];
const UDID = process.argv[3] || process.env.SIMDEV || "20B3E400-B140-4C0D-A981-A87BDBEDAEF9";
const BUNDLE = "com.mattrb.dingbat";
const ROMS = new URL("../../tests/roms/", import.meta.url).pathname;
const CASES = (process.env.CASES || "rename,keep,handoff,ring,added,first,away,reset").split(",");
if (!APP) { console.error("usage: node ios/e2e/drive-clash.mjs <Dingbat.app> [udid]"); process.exit(2); }

const sleep = (ms) => new Promise((r) => setTimeout(r, ms));
const simctl = (...a) => execFileSync("xcrun", ["simctl", ...a], { encoding: "utf8" });
const trySimctl = (...a) => {
  try { return execFileSync("xcrun", ["simctl", ...a], { encoding: "utf8", stdio: ["ignore", "pipe", "ignore"] }); } catch { return ""; }
};
const post = (name) => simctl("spawn", UDID, "notifyutil", "-p", "com.mattrb.dingbat.debug." + name);
// DebugEvents' state: bit 0 paused, 2 a game, 3 the sync's ring.
const state = () => Number(simctl("spawn", UDID, "notifyutil", "-g", "com.mattrb.dingbat.debug.state").trim().split(/\s+/).pop());
const until = async (what, fn, ms = 30000) => {
  for (const end = Date.now() + ms; ;) {
    const v = fn();
    if (v) return v;
    if (Date.now() > end) throw new Error("timed out waiting for " + what);
    await sleep(500);
  }
};

// The fake Drive over HTTP for `-drive-stub`; while the gate is shut every
// request (tokeninfo too) waits.
let drive = makeDrive();
let gate = Promise.resolve();
const server = createServer(async (req, res) => {
  const chunks = [];
  for await (const c of req) chunks.push(c);
  await gate;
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

// A file on Drive as another device left it.
let seeded = 0;
const seed = (name, bytes) => {
  const t = new Date(Date.parse("2026-09-01T10:00:00Z") + 1000 * seeded).toISOString();
  drive.files.push({ id: "seed" + seeded++, name, bytes: Buffer.from(bytes), modifiedTime: t, createdTime: t });
};
const seedLibrary = (lib) => seed("library", JSON.stringify({ recents: [], tomb: [], ren: [], ...lib }));

let data = "";
// The app's log (applog.mjs), in its own tmp/.
const log = () => join(data, "tmp/e2e-app.log");
const simEnv = { ...process.env, SIMCTL_CHILD_OS_ACTIVITY_DT_MODE: "1" };
const games = () => join(data, "Library/Application Support/dingbat/games");
const romsDir = () => join(data, "Documents/roms");
// A fresh install holding `roms` ({ name: [rom, save] }), launched with `args`.
const install = (roms, args) => {
  trySimctl("terminate", UDID, BUNDLE);
  trySimctl("uninstall", UDID, BUNDLE);
  simctl("install", UDID, APP);
  data = simctl("get_app_container", UDID, BUNDLE, "data").trim();
  mkdirSync(romsDir(), { recursive: true });
  for (const [name, [rom, save]] of Object.entries(roms)) {
    writeFileSync(join(romsDir(), name), rom);
    // Imported long ago: older than any rename marker.
    utimesSync(join(romsDir(), name), new Date("2026-01-01"), new Date("2026-01-01"));
    if (save) {
      mkdirSync(join(games(), name), { recursive: true });
      writeFileSync(join(games(), name, "rom.sav"), save);
    }
  }
  return () => launch(...args);
};
const launch = (...args) => {
  trySimctl("terminate", UDID, BUNDLE);
  appLog?.stop();
  appLog = streamAppLog(UDID, log());
  execFileSync("xcrun", ["simctl", "launch", UDID, BUNDLE, "-audio.muted", "YES",
                         "-debug-events", ...args], { env: simEnv });
};
// The sync state as this account's, before a launch: every field, or the app
// takes none of it.
const syncState = (o) => {
  mkdirSync(games(), { recursive: true });
  writeFileSync(join(games(), "../gdrive_sync.json"), JSON.stringify({
    acct: "acct1", queueUp: [], queueDel: [], queueRen: [], tomb: [], ren: [], sigs: {}, rmt: {}, delTs: {},
    parked: {}, connected: false, tokenExp: 0, saveHook: { url: "", ts: 0, dirty: false }, ...o }));
};
// The app's log, streamed from each launch (applog.mjs).
let appLog = null;
const appToasts = () => (data && existsSync(log()) ? readFileSync(log(), "utf8") : "").split("\n")
  .filter((l) => l.includes("toast: ")).map((l) => l.replace(/^.*toast: /, ""));
const romNamed = (bytes) => readdirSync(romsDir()).find((n) => readFileSync(join(romsDir(), n)).equals(bytes));

const A = readFileSync(ROMS + "gblinktest.gb"), B = readFileSync(ROMS + "gbedge.gb"), C = readFileSync(ROMS + "lcdflicker.gb");
const save = (v) => Buffer.alloc(8192, v);

let failed = false;
const run = async (name, body) => {
  if (!CASES.includes(name)) return;
  drive = makeDrive();
  seeded = 0;
  gate = Promise.resolve();
  try {
    await body();
    console.log("ok   " + name);
  } catch (e) {
    failed = true;
    console.error("FAIL " + name + ": " + e.message);
    console.error("  drive log tail: " + JSON.stringify(drive.log.slice(-12)));
    console.error("  app toasts: " + appToasts().join(" / "));
  } finally {
    trySimctl("terminate", UDID, BUNDLE);
  }
};

try {
  trySimctl("boot", UDID);
  simctl("bootstatus", UDID);

  await run("rename", async () => {
    const theirs = save(0x11), mine = save(0x22);
    seed("rom:Better.gb", A);
    seed("save:Better.gb", theirs);
    seedLibrary({ recents: [{ name: "Better.gb", ts: Date.now() - 60000 }],
                  ren: [{ from: "Game.gb", to: "Better.gb", ts: Date.now() - 60000 }] });
    install({ "Game.gb": [B, mine] }, ["-drive-stub", base])();
    await until("this device's game on Drive", () => drive.files.some((f) => f.name.startsWith("rom:") && f.bytes.equals(B)), 40000);
    await sleep(5000);
    const here = romNamed(B);
    console.log("  this device's game is now " + here + "; Drive: " + drive.files.map((f) => f.name).join(", "));
    assert.ok(readFileSync(join(games(), here, "rom.sav")).equals(mine), "it kept its own save");
    assert.ok(drive.get("save:Better.gb").bytes.equals(theirs), "Drive's Better keeps its save");
    assert.ok(drive.get("save:" + here)?.bytes.equals(mine), "its own save went up under its name");
    assert.equal(here, "Game (2).gb");
  });

  await run("keep", async () => {
    const start = install({ "Pocket.gb": [A] }, []);
    for (const [n, name, bytes] of [[1, "Pocket.gb", B], [2, "Pocket (2).gb", C]]) {
      mkdirSync(join(data, "tmp/e2e-open", String(n)), { recursive: true });
      writeFileSync(join(data, "tmp/e2e-open", String(n), name), bytes);
    }
    start();
    await sleep(4000);
    post("open-next");   // another "Pocket.gb": the question, offering "Pocket (2).gb"
    await sleep(2000);
    post("open-next");   // meanwhile a different "Pocket (2).gb" goes in
    await until("the second file added", () => existsSync(join(romsDir(), "Pocket (2).gb")), 10000);
    await sleep(1500);
    post("rom-clash-both");
    await sleep(3000);
    const roms = readdirSync(romsDir()).sort();
    console.log("  ROMs: " + roms.join(", "));
    assert.ok(readFileSync(join(romsDir(), "Pocket (2).gb")).equals(C), "the file added meanwhile is untouched");
    assert.ok(readFileSync(join(romsDir(), "Pocket.gb")).equals(A), "and so is the first");
    assert.equal(romNamed(B), "Pocket (3).gb", "Keep both took a free name");
  });

  await run("handoff", async () => {
    const mine = save(0x33), theirs = save(0x44);
    seed("rom:Pocket.gb", B);
    seed("save:Pocket.gb", theirs);
    seedLibrary({ recents: [{ name: "Pocket.gb", ts: Date.now() - 60000 }] });
    let open;
    gate = new Promise((r) => { open = r; });
    install({ "Pocket.gb": [A, mine] }, ["-drive-stub", base, "-autoplay", "Pocket.gb", "-home-after", "3"])();
    // In memory, paused on the home screen, before Drive answers.
    await until("the game paused at home", () => (state() & 5) === 5, 30000);
    await sleep(1500);
    open();
    await until("a sync round", () => drive.log.filter((e) => e.method === "GET" && !e.name).length >= 2, 30000);
    await sleep(8000);
    const said = appToasts();
    console.log("  app toasts: " + said.join(" / "));
    assert.ok(readFileSync(log(), "utf8").includes("Dingbat["), "the app's log was read");
    assert.ok(!said.some((t) => t.includes("was played on")), "no hand-off of the other game");
    assert.ok(readFileSync(join(games(), "Pocket.gb", "rom.sav")).equals(mine), "the game's save is its own");
    assert.ok(drive.get("save:Pocket.gb").bytes.equals(theirs), "and Drive's is the other game's");
  });

  await run("ring", async () => {
    let open;
    gate = new Promise((r) => { open = r; });
    install({}, ["-drive-stub", base])();
    await until("the boot's ring", () => state() & 8, 15000);
    // A quiet pull, and a second queued behind it, while tokeninfo waits.
    post("pull");
    await sleep(500);
    post("pull");
    await sleep(11000); // past the boot's 8 s tokeninfo deadline
    open();
    await until("the pulls", () => drive.log.filter((e) => e.method === "GET" && !e.name).length >= 2, 20000);
    await sleep(4000);
    assert.equal(state() & 8, 0, "the ring is down");
  });

  const theAccounts = (name, rom, bytes) => {
    seed("rom:" + name, rom);
    seed("save:" + name, bytes);
    seedLibrary({ recents: [{ name, ts: Date.now() - 60000 }] });
  };
  const saved = (name) => { try { return readFileSync(join(games(), name, "rom.sav")); } catch { return null; } };
  const is = (got, v, what) => assert.ok(got?.equals(save(v)), what + " (" + (got ? got[0] : "missing") + ")");

  await run("added", async () => {
    theAccounts("Game.gb", A, save(0x42));
    const start = install({ "Game.gb": [A, save(5)] }, ["-drive-stub", base, "-autoplay", "Game.gb", "-home-after", "6"]);
    syncState({ queueUp: ["save:Game.gb"] });
    start();
    await until("its session on Drive", () => drive.get("stateauto:Game.gb"));
    await sleep(8000);
    is(saved("Game.gb"), 5, "this one here, until asked");
    is(drive.get("save:Game.gb")?.bytes, 0x42, "Drive's save as it was");
    assert.equal(appToasts().filter((t) => t.includes("since you opened it here")).length, 1, "one offer");
    launch("-drive-stub", base);
    await until("Drive's save here", () => saved("Game.gb")?.equals(save(0x42)));
    await sleep(3000);
    is(drive.get("save:Game.gb")?.bytes, 0x42, "Drive's save after");
    const kept = JSON.parse(readFileSync(join(games(), "Game.gb/oldsave.json"), "utf8"));
    assert.equal(Buffer.from(kept.data ?? "", "base64")[0], 5, "this one kept");
  });

  await run("first", async () => {
    theAccounts("Game.gb", A, save(0x42));
    const start = install({ "Game.gb": [A, save(5)] }, ["-game-action", "rename:Game.gb:Mine"]);
    syncState();
    start();
    await until("the rename", () => existsSync(join(romsDir(), "Mine.gb")));
    await sleep(1000);
    launch("-drive-stub", base);
    await until("it on Drive under its name", () => drive.get("save:Mine.gb"));
    await sleep(3000);
    is(drive.get("save:Game.gb")?.bytes, 0x42, "Drive's save as it was");
    is(drive.get("save:Mine.gb").bytes, 5, "and this one's");
    is(saved("Mine.gb"), 5, "here too");
  });

  await run("away", async () => {
    theAccounts("Game.gb", A, save(0x42));
    const start = install({ "Game.gb": [B, save(5)], "Game (2).gb": [C] }, ["-game-action", "delete:Game (2).gb"]);
    syncState();
    start();
    await until("the (2) gone", () => !existsSync(join(romsDir(), "Game (2).gb")));
    await sleep(1000);
    launch("-drive-stub", base);
    await until("this device's game on Drive", () => drive.get("save:Game (3).gb") ?? drive.get("save:Game (2).gb"));
    await sleep(3000);
    is(drive.get("save:Game (3).gb")?.bytes, 5, "past the deleted name");
    is(saved("Game (3).gb"), 5, "and here");
    is(drive.get("save:Game.gb")?.bytes, 0x42, "Drive's save as it was");
  });

  await run("reset", async () => {
    theAccounts("Pocket.gb", B, save(0x44));
    let open;
    gate = new Promise((r) => { open = r; });
    const start = install({ "Pocket.gb": [A] }, ["-drive-stub", base, "-autoplay", "Pocket.gb", "-home-after", "3"]);
    syncState({ queueDel: ["save:Pocket.gb"], delTs: { "save:Pocket.gb": Date.now() } });
    start();
    await until("the game paused at home", () => (state() & 5) === 5, 30000);
    await sleep(1500);
    open();
    await until("a sync round", () => drive.log.filter((e) => e.method === "GET" && !e.name).length >= 2, 30000);
    await sleep(8000);
    is(drive.get("save:Pocket.gb")?.bytes, 0x44, "Drive's save is the other game's");
  });
} finally {
  trySimctl("terminate", UDID, BUNDLE);
  trySimctl("shutdown", UDID);
  server.close();
}
process.exit(failed ? 1 : 0);
