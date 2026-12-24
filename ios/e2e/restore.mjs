// A dingbat export added back on the iOS app, in a headless simulator: which
// game its saves go to, what is asked, what each answer leaves on disk, and
// what Drive makes of it. The exports are the web's own (exportPackage), and
// one case reads the app's with the web's reader. Nothing leaves the machine
// (Drive is web/e2e/fakedrive.mjs), and the app runs muted.
//
//   node ios/e2e/restore.mjs <Dingbat.app (Debug)> [simulator udid]
//
// CASES=renamed,both runs only those; two simulators can share the list.

import { createServer } from "node:http";
import { execFileSync } from "node:child_process";
import { readFileSync, writeFileSync, mkdirSync, existsSync, readdirSync, statSync, utimesSync } from "node:fs";
import { webcrypto } from "node:crypto";
import { join } from "node:path";
import assert from "node:assert/strict";
import { makeDrive } from "../../web/e2e/fakedrive.mjs";
import { loadApp } from "../../web/tests/helpers.mjs";
import { streamAppLog } from "./applog.mjs";

const APP = process.argv[2];
const UDID = process.argv[3] || process.env.SIMDEV || "20B3E400-B140-4C0D-A981-A87BDBEDAEF9";
const BUNDLE = "com.mattrb.dingbat";
const ROMS = new URL("../../tests/roms/", import.meta.url).pathname;
const ALL = "renamed,inzip,pick,replace,keepstates,both,cancel,damaged,batch,drive,rename,readd,late,again,added,played";
const CASES = (process.env.CASES || ALL).split(",");
if (!APP) { console.error("usage: node ios/e2e/restore.mjs <Dingbat.app> [udid]"); process.exit(2); }

const sleep = (ms) => new Promise((r) => setTimeout(r, ms));
const simctl = (...a) => execFileSync("xcrun", ["simctl", ...a], { encoding: "utf8" });
const trySimctl = (...a) => {
  try { return execFileSync("xcrun", ["simctl", ...a], { encoding: "utf8", stdio: ["ignore", "pipe", "ignore"] }); } catch { return ""; }
};
const until = async (what, fn, ms = 25000) => {
  for (const end = Date.now() + ms; ;) {
    const v = fn();
    if (v) return v;
    if (Date.now() > end) throw new Error("timed out waiting for " + what);
    await sleep(250);
  }
};

let drive = makeDrive();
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

// ── The app ────────────────────────────────────────────────────────────────
let data = "", appLog = null;
const docs = (...p) => join(data, "Documents", ...p);
const file = (game, name) => join(data, "Library/Application Support/dingbat/games", game, name);
const read = (game, name) => (existsSync(file(game, name)) ? readFileSync(file(game, name)) : null);
const json = (game, name) => JSON.parse(read(game, name) ?? "null");
const roms = () => (existsSync(docs("roms")) ? readdirSync(docs("roms")).sort() : []);
const put = (path, bytes) => { mkdirSync(join(path, ".."), { recursive: true }); writeFileSync(path, bytes); };
// A fresh install holding `games` ({ name: { rom, files } }).
const install = (games = {}) => {
  trySimctl("terminate", UDID, BUNDLE);
  trySimctl("uninstall", UDID, BUNDLE);
  simctl("install", UDID, APP);
  data = simctl("get_app_container", UDID, BUNDLE, "data").trim();
  for (const [name, { rom, files = {} }] of Object.entries(games)) {
    put(docs("roms", name), rom);
    utimesSync(docs("roms", name), new Date("2026-01-01"), new Date("2026-01-01"));
    for (const [f, bytes] of Object.entries(files)) put(file(name, f), bytes);
  }
};
const start = async (...args) => {
  trySimctl("terminate", UDID, BUNDLE);
  await appLog?.stop();
  const path = join(data, "tmp/e2e-app.log");
  mkdirSync(join(data, "tmp"), { recursive: true });
  appLog = streamAppLog(UDID, path);
  execFileSync("xcrun", ["simctl", "launch", UDID, BUNDLE, "-audio.muted", "YES", "-debug-events", ...args],
               { env: { ...process.env, SIMCTL_CHILD_OS_ACTIVITY_DT_MODE: "1" } });
};
const said = () => (data && existsSync(join(data, "tmp/e2e-app.log")) ? readFileSync(join(data, "tmp/e2e-app.log"), "utf8") : "")
  .split("\n").map((l) => l.match(/\] ((?:toast|notice|asked): .*)$/)?.[1]).filter(Boolean);
const told = (text) => until("“" + text + "”", () => said().find((l) => l.includes(text)));
// The files added together, as picked in Add games.
const add = async (files, ...args) => {
  for (const [name, bytes] of Object.entries(files)) put(docs("add", name), bytes);
  await start("-add-files", "add", ...args);
};

// ── The web's exports ──────────────────────────────────────────────────────
const A = readFileSync(ROMS + "gblinktest.gb"), B = readFileSync(ROMS + "gbedge.gb");
const T = Date.UTC(2026, 9, 7, 11, 48), G = "Game.gb";
const fill = (n, v) => new Uint8Array(n).fill(v);
const jpeg = (n) => new Blob([Uint8Array.from([0xff, 0xd8, n])], { type: "image/jpeg" });
const web = await loadApp();
web.sandbox.crypto = webcrypto;
const progress = {
  ["save:" + G]: fill(8192, 1), ["save:" + G + "-p2"]: fill(8192, 2),
  ["state:" + G]: fill(30, 3), ["statemeta:" + G]: { thumb: "data:image/webp;base64,AAEC", ts: T },
  ["state:" + G + ":slot3"]: fill(31, 4),
  ["stateauto:" + G]: { bytes: fill(40, 5), ts: T, saveSig: "8192:77" }, ["sessionpic:" + G]: { ts: T, blob: jpeg(41) },
  ["ckpts:" + G]: { play: 5000, list: [{ slot: 4, ts: T, play: 5000, saveSig: "8192:77" },
                                       { slot: 1, ts: T - 3600e3, play: 2000, saveSig: null }] },
  ["ckpt4:" + G]: { bytes: fill(40, 5), ts: T, play: 5000, saveSig: "8192:77", pic: jpeg(41) },
  ["ckpt1:" + G]: { bytes: fill(52, 7), ts: T - 3600e3, play: 2000, saveSig: null, pic: null },
  ["oldsave:" + G]: { data: fill(8192, 8), at: T, del: T, kept: T, why: "deleted" },
};
const cheats = [{ name: "Money", codes: "0199D8D6", enabled: true, error: "" }];
const webExport = async (records, { rom = false } = {}) => {
  web.idb.clear();
  web.idb.set("rom:" + G, { name: G, data: new Uint8Array(A) });
  web.idb.set("cheats:" + G, cheats);
  for (const [k, v] of Object.entries(records)) web.idb.set(k, v);
  const items = (await web.runIn("exportInventory")(G)).filter((i) => rom || i.kind !== "rom");
  const { blob } = web.runIn("exportPackage")(G, items, T, await web.runIn("romIdentity")(new Uint8Array(A)));
  return Buffer.from(await blob.arrayBuffer());
};
const webRead = async (bytes) => {
  const zip = await web.runIn("unzip")(new Uint8Array(bytes).buffer);
  return web.runIn("readProgress")(zip, await web.runIn("exportInfo")(zip));
};
// The account's own Game on Drive, a day old, with a save of its own.
const theAccounts = () => {
  const t = new Date(Date.now() - 86400e3).toISOString();
  for (const [i, [name, bytes]] of Object.entries({ ["rom:" + G]: A, ["save:" + G]: fill(8192, 66),
    library: JSON.stringify({ recents: [{ name: G, ts: T }], tomb: [], ren: [] }) }).entries()) {
    drive.files.push({ id: "seed" + i, name, bytes: Buffer.from(bytes), modifiedTime: t, createdTime: t });
  }
};
const is = (got, n, v, what) => assert.ok(got?.equals(Buffer.from(fill(n, v))), what + " (" + (got ? got.length + " bytes of " + got[0] : "missing") + ")");
// Everything in `progress`, on disk as `game`'s.
const whole = (game) => {
  is(read(game, "rom.sav"), 8192, 1, "the battery");
  is(read(game, "rom-p2.sav"), 8192, 2, "Player 2's");
  is(read(game, "state0.state"), 30, 3, "the quick state");
  is(read(game, "state3.state"), 31, 4, "slot 3");
  is(read(game, "session.state"), 40, 5, "the session");
  assert.equal(json(game, "session.json").saveSig, "8192:77");
  assert.equal(read(game, "session.jpg")?.[2], 41);
  is(read(game, "ckpt4.state"), 40, 5, "the checkpoint the session is");
  is(read(game, "ckpt1.state"), 52, 7, "the earlier one");
  assert.deepEqual(json(game, "ckpts.json").list.map((c) => [c.slot, c.ts, c.play]).sort(), [[1, T - 3600e3, 2000], [4, T, 5000]]);
  const old = json(game, "oldsave.json");
  assert.equal(old.why, "deleted");
  assert.ok(Date.now() - old.del < 60000, "its 30 days start at the restore");
};

let failed = false;
const run = async (name, body) => {
  if (!CASES.includes(name)) return;
  drive = makeDrive();
  const t = Date.now();
  try {
    await body();
    console.log(`ok   ${name} (${((Date.now() - t) / 1000).toFixed(0)} s)`);
  } catch (e) {
    failed = true;
    console.error("FAIL " + name + ": " + e.message);
    console.error("  told: " + said().join(" / ") + "\n  ROMs: " + roms().join(", "));
  } finally {
    trySimctl("terminate", UDID, BUNDLE);
  }
};

try {
  trySimctl("boot", UDID);
  simctl("bootstatus", UDID);

  // The library's copy is found by its bytes, whatever it is called; and
  // the app's own export of it reads back on the web as the web's did.
  await run("renamed", async () => {
    const zip = await webExport(progress);
    install({ "Mine.gb": { rom: A }, "Game.gb": { rom: B } });
    await add({ "x.zip": zip });
    await told("“Mine” restored");
    whole("Mine.gb");
    assert.equal(read("Game.gb", "rom.sav"), null, "not the other game of the export's name");
    // -sheet export opens the newest game's.
    await start("-sheet", "export", "-export-go", "save,states,kept");
    const out = await until("the app's export", () => existsSync(docs("Exports")) && readdirSync(docs("Exports")).find((f) => f.endsWith(".zip")));
    await sleep(500);
    const theirs = await webRead(zip), ours = await webRead(readFileSync(docs("Exports", out)));
    const plain = (p) => Array.from(p.files, (f) => [f.kind, f.player, f.slot, f.sharedSlot, f.ts, f.play, f.saveSig, f.why, f.at, Buffer.from(f.data).toString("base64")]);
    assert.deepEqual(plain(ours), plain(theirs));
    assert.equal(ours.sha256, theirs.sha256);
  });

  await run("inzip", async () => {
    install();
    await add({ "x.zip": await webExport(progress, { rom: true }) });
    await told("“Game” restored");
    assert.deepEqual(roms(), ["Game.gb"]);
    whole("Game.gb");
  });

  await run("pick", async () => {
    install();
    put(docs("wrong.gb"), B);
    put(docs("Right one.gb"), A);
    await add({ "x.zip": await webExport(progress) }, "-answer-rom-warn", "-restore-game", "wrong.gb,Right one.gb");
    await told("“Right one” restored");
    assert.deepEqual(said().filter((l) => l.startsWith("asked")), ["asked: Restore “Game”?", "asked: That's a Different Game"]);
    whole("Right one.gb");
  });

  const mine = { "rom.sav": fill(8192, 99), "state5.state": fill(9, 55), "session.state": fill(9, 56),
                 "session.json": JSON.stringify({ ts: T, saveSig: null }) };

  await run("replace", async () => {
    install({ [G]: { rom: A, files: mine } });
    await add({ "x.zip": await webExport(progress) }, "-answer-rom-clash", "replace");
    await told("“Game” restored");
    is(read(G, "rom.sav"), 8192, 1, "the export's battery");
    is(read(G, "session.state"), 40, 5, "the export's session");
    assert.equal(read(G, "state5.state"), null, "a slot the export has nothing for goes");
    const old = json(G, "oldsave.json");
    assert.equal(old.why, "replaced", "the battery it displaced is the kept save");
    assert.deepEqual(roms(), [G]);
  });

  await run("keepstates", async () => {
    install({ [G]: { rom: A, files: mine } });
    await add({ "x.zip": await webExport({ ["save:" + G]: fill(8192, 1) }) }, "-answer-rom-clash", "replace");
    await told("“Game” restored");
    is(read(G, "rom.sav"), 8192, 1, "the export's battery");
    is(read(G, "state5.state"), 9, 55, "no states in the export: these stay");
  });

  await run("both", async () => {
    install({ [G]: { rom: A, files: mine } });
    await add({ "x.zip": await webExport(progress) }, "-answer-rom-clash", "both");
    await told("“Game (2)” restored");
    whole("Game (2).gb");
    is(read(G, "rom.sav"), 8192, 99, "the game's own save");
    is(read(G, "state5.state"), 9, 55, "and state");
    assert.ok(readFileSync(docs("roms", "Game (2).gb")).equals(A));
  });

  await run("cancel", async () => {
    install({ [G]: { rom: A, files: mine } });
    await add({ "x.zip": await webExport(progress) }, "-answer-rom-clash", "cancel");
    await sleep(6000);
    is(read(G, "rom.sav"), 8192, 99, "the game's own save");
    assert.deepEqual([roms(), read(G, "oldsave.json"), read(G, "state3.state")], [[G], null, null]);
  });

  await run("damaged", async () => {
    install({ [G]: { rom: A } });
    const zip = await webExport(progress);
    zip[zip.indexOf(Buffer.from(fill(31, 4)))] ^= 1;
    await add({ "x.zip": zip });
    await told("That export is damaged, so nothing was restored");
    assert.deepEqual([read(G, "rom.sav"), read(G, "session.state")], [null, null]);
  });

  await run("batch", async () => {
    install({ [G]: { rom: A } });
    await add({ "x.zip": await webExport(progress), "Other.gb": B });
    await until("the other file added", () => roms().includes("Other.gb"));
    await sleep(2500);
    assert.equal(read(G, "rom.sav"), null, "an export among others restores nothing");
  });

  // Restored before this device has ever seen Drive, which has the same game
  // with saves of its own: neither goes over the other.
  await run("drive", async () => {
    install({ [G]: { rom: A } });
    await add({ "x.zip": await webExport(progress) });
    await told("“Game” restored");
    theAccounts();
    await start("-drive-stub", base);
    await told("Drive already has “Game”. The one you restored is now “Game (2)”.");
    await until("the restored game on Drive", () => drive.get("stateauto:Game (2).gb") && drive.get("save:Game (2).gb"));
    is(drive.get("save:" + G).bytes, 8192, 66, "Drive's save as it was");
    whole("Game (2).gb");
    const support = (f) => JSON.parse(readFileSync(join(data, "Library/Application Support/dingbat", f)));
    // Drive's Game is a tile that comes down when it is opened.
    assert.deepEqual([roms(), support("recent.json").map((r) => r.name).sort()], [["Game (2).gb"], ["Game (2).gb", G]]);
    const mark = () => support("gdrive_sync.json").restored ?? [];
    await until("the mark cleared", () => mark().length === 0);
  });

  // Restored on a signed-out device and renamed there: the account's game of
  // that name keeps its name and its save.
  await run("rename", async () => {
    drive = makeDrive();
    install({ [G]: { rom: A } });
    await add({ "x.zip": await webExport(progress) });
    await told("“Game” restored");
    trySimctl("terminate", UDID, BUNDLE);
    const at = join(data, "Library/Application Support/dingbat/gdrive_sync.json");
    writeFileSync(at, JSON.stringify({ ...JSON.parse(readFileSync(at)), acct: "acct1" }));
    await start("-game-action", "rename:" + G + ":Mine");
    await told("Renamed to “Mine”");
    theAccounts();
    await start("-drive-stub", base);
    await until("the renamed game on Drive", () => drive.get("stateauto:Mine.gb") && drive.get("save:Mine.gb"));
    await sleep(3000);
    is(drive.get("save:" + G)?.bytes, 8192, 66, "Drive's save as it was");
    is(drive.get("save:Mine.gb").bytes, 8192, 1, "the restored save under the new name");
    whole("Mine.gb");
  });

  // Deleted everywhere, then its export added: the game is back, by its name.
  await run("readd", async () => {
    drive = makeDrive();
    install({ [G]: { rom: A, files: { "rom.sav": fill(8192, 5) } } });
    await start("-drive-stub", base);
    await until("the game on Drive", () => drive.get("rom:" + G) && drive.get("save:" + G));
    await start("-drive-stub", base, "-game-action", "delete:" + G);
    await until("the game off Drive", () => !drive.get("rom:" + G) && !drive.get("save:" + G) && !roms().length);
    await sleep(3000);
    await add({ "x.zip": await webExport(progress, { rom: true }) }, "-drive-stub", base);
    await told("“Game” restored");
    await until("the restored save on Drive", () => drive.get("save:" + G) ?? drive.get("save:Game (2).gb"));
    await sleep(3000);
    assert.deepEqual(roms(), [G]);
    is(drive.get("save:" + G)?.bytes, 8192, 1, "Drive's save is the restored one");
    assert.deepEqual(said().filter((l) => /already has/.test(l)), []);
  });

  // The file of a game only on Drive added and synced, and an export of it
  // restored after: the account's save is not this device's to replace.
  await run("late", async () => {
    drive = makeDrive();
    install();
    theAccounts();
    put(docs("add", G), A);
    await start("-drive-stub", base, "-add-files", "add", "-home-after", "4");
    await until("the ROM noted as Drive's", () => {
      try { return JSON.parse(readFileSync(join(data, "Library/Application Support/dingbat/gdrive_sync.json"))).sigs?.["rom:" + G]; } catch { return null; }
    });
    trySimctl("terminate", UDID, BUNDLE);
    // As if the save had not come down: only then is the restore not asked about.
    execFileSync("rm", ["-f", file(G, "rom.sav"), docs("add", G)]);
    const at = join(data, "Library/Application Support/dingbat/gdrive_sync.json");
    const st = JSON.parse(readFileSync(at));
    for (const m of [st.sigs, st.rmt]) delete m["save:" + G];
    writeFileSync(at, JSON.stringify({ ...st, connected: false }));
    await add({ "x.zip": await webExport(progress) });
    await told("“Game” restored");
    await start("-drive-stub", base);
    await until("the restored game on Drive", () => drive.get("save:Game (2).gb"));
    await sleep(3000);
    is(drive.get("save:" + G)?.bytes, 8192, 66, "Drive's save as it was");
    is(drive.get("save:Game (2).gb").bytes, 8192, 1, "the restored save beside it");
  });

  // A "(2)" added and deleted before Drive ever heard of it: a restored game
  // moves past its name, whose tombstone, still only here, would take it.
  await run("again", async () => {
    const away = ["-drive-stub", "http://127.0.0.1:1"];
    drive = makeDrive();
    install({ [G]: { rom: A }, "Game (2).gb": { rom: B } });
    theAccounts();
    await start(...away, "-game-action", "delete:Game (2).gb");
    await until("it gone here", () => !roms().includes("Game (2).gb"));
    await sleep(1000);
    await add({ "x.zip": await webExport(progress) }, ...away);
    await told("“Game” restored");
    await start("-drive-stub", base);
    await until("the restored game on Drive", () => drive.get("save:Game (3).gb"));
    await sleep(3000);
    whole("Game (3).gb");
    is(drive.get("save:" + G)?.bytes, 8192, 66, "Drive's save as it was");
  });

  // The file of a game only on Drive, here and saved in while it is played:
  // offered Drive's, not sent over it; closed, Drive's lands and this one is
  // kept.
  await run("added", async () => {
    drive = makeDrive();
    install({ [G]: { rom: A, files: { "rom.sav": fill(8192, 5) } } });
    theAccounts();
    put(join(data, "Library/Application Support/dingbat/gdrive_sync.json"),
        JSON.stringify({ acct: "acct1", queueUp: ["save:" + G] }));
    await start("-drive-stub", base, "-autoplay", G, "-home-after", "6");
    await until("its session on Drive", () => drive.get("stateauto:" + G));
    await sleep(8000);
    is(read(G, "rom.sav"), 8192, 5, "this one here, until asked");
    is(drive.get("save:" + G)?.bytes, 8192, 66, "Drive's save as it was");
    assert.equal(said().filter((l) => l.includes("since you opened it here")).length, 1, said().join(" | "));
    await start("-drive-stub", base);
    await told("has another device's save now");
    await sleep(3000);
    is(drive.get("save:" + G)?.bytes, 8192, 66, "Drive's save after");
    is(read(G, "rom.sav"), 8192, 66, "and here now");
    assert.equal(Buffer.from(json(G, "oldsave.json")?.data ?? "", "base64")[0], 5, "this one kept");
  });

  // Real play: exported, the app wiped, restored, and a moment resumed.
  await run("played", async () => {
    install({ [G]: { rom: A } });
    await start("-autoplay", G, "-ckpt-every", "3", "-home-after", "9");
    await until("a session", () => read(G, "session.state") && (json(G, "ckpts.json")?.list.length ?? 0) > 1);
    await start("-sheet", "export", "-export-go", "rom,save,states");
    const out = await until("the export", () => existsSync(docs("Exports")) && readdirSync(docs("Exports")).find((f) => f.endsWith(".zip")));
    await sleep(500);
    const zip = readFileSync(docs("Exports", out)), session = read(G, "session.state");
    install();
    await add({ "x.zip": zip });
    await told("“Game” restored");
    assert.ok(read(G, "session.state").equals(session));
    assert.ok(json(G, "ckpts.json").list.length > 1);
    await start("-autoplay", G, "-resume-moment", "1", "-home-after", "5");
    await until("play after the moment", () => statSync(file(G, "session.state")).mtimeMs > Date.now() - 4000);
    assert.deepEqual(said().filter((l) => /couldn't|didn't|failed/i.test(l)), []);
  });
} finally {
  trySimctl("terminate", UDID, BUNDLE);
  trySimctl("shutdown", UDID);
  server.close();
}
await appLog?.stop();
process.exit(failed ? 1 : 0);
