// The app's log, for the scripts in ios/e2e. On the current simulator
// runtime `simctl launch --stderr/--stdout` writes nothing, and NSLog goes
// only to the unified log, so the app's lines are streamed from there
// (`log stream`) into a file, from just before its launch until stop().
// Each line keeps NSLog's own shape, "date time Dingbat[pid:tid] message",
// so a reader that matches "] toast: " or "netlink: " reads it as it did.
// The app logs with NSLog only (no print, no raw stderr writes).

import { spawn, execFileSync } from "node:child_process";
import { writeFileSync, appendFileSync } from "node:fs";

const live = new Set();
process.on("exit", () => { for (const p of live) p.kill(); });

// "2026-12-17 11:05:16.477 Df Dingbat[67371:21e10a5] (Foundation) netlink: x"
//   -> "2026-12-17 11:05:16.477 Dingbat[67371:21e10a5] netlink: x"
const SHAPE = /^(\S+ \S+) \S+ (\S+\[[^\]]+\]) (?:\([^)]*\) )?(.*)$/;

export const streamAppLog = (udid, path, proc = "Dingbat") => {
  writeFileSync(path, "");
  const p = spawn("xcrun", ["simctl", "spawn", udid, "log", "stream", "--style", "compact",
                            "--predicate", `process == "${proc}"`], { stdio: ["ignore", "pipe", "ignore"] });
  live.add(p);
  let rest = "";
  const take = (text) => {
    const lines = (rest + text).split("\n");
    rest = lines.pop();
    const out = lines.map((l) => l.match(SHAPE)).filter(Boolean).map((m) => `${m[1]} ${m[2]} ${m[3]}`);
    // A reinstall takes the container (and a log kept there) with it.
    try { if (out.length) appendFileSync(path, out.join("\n") + "\n"); } catch {}
  };
  p.stdout.setEncoding("utf8");
  p.stdout.on("data", take);
  const exited = new Promise((r) => p.once("exit", r));
  // The stream attaches before the app starts.
  execFileSync("sleep", ["1"]);
  return {
    path,
    async stop() {
      if (!live.has(p)) return;
      await new Promise((r) => setTimeout(r, 500));
      p.kill();
      await exited;
      if (rest) take("\n");
      live.delete(p);
    },
  };
};
