// Who may unpause the core. Every pausing surface (the home screen, Report a
// Bug, the clip picker, the peer in a rollback session) writes the one global
// `paused`, so each of these replays a trace from tools/formal/WebState/RunPause.lean
// in which some other writer undoes it: the game runs behind the surface
// meant to freeze it, or the pause button's icon stops saying what the core
// does.

import test from "node:test";
import assert from "node:assert/strict";
import { loadApp, observers, settle, withAudio as audioOn } from "./helpers.mjs";

// A game on screen: what loadRom leaves behind, without booting a core.
const inGame = async (extra = "") => {
  const app = await loadApp();
  app.runIn(`
    currentRomName = "rom.gba";
    currentOriginalName = "Game.gba";
    document.body.classList.add("has-game", "running");
    // The click path has a 350ms lockout vs pointerup; back-date the stamp.
    pausePointerTs = -10000;
    ${extra}
    0`);
  return app;
};

const paused = (app) => app.runIn("paused");
// What the pause button shows: its paused class is the Resume icon.
const icon = (app) =>
  app.runIn('pauseButton.classList.contains("paused")') ? "Resume" : "Pause";

// A key as the document's capture listener sees it.
const key = (app, code) =>
  app.dispatchDoc("keydown", { code, target: app.document.body, repeat: false });

test("Space on the home screen leaves the hidden game paused (bug_space_on_home_runs_game)",
  async () => {
    const app = await inGame();
    app.runIn("showMainMenu()");
    assert.equal(paused(app), true, "the home screen froze the game");
    await key(app, "Space");
    assert.equal(paused(app), true, "Space must not run the game behind the library");
  });

test("Period on the home screen does not step the hidden game", async () => {
  const app = await inGame(`
    globalThis.__ticks = 0;
    globalThis.Module = { _loop_tick: () => { __ticks++; } };
  `);
  app.runIn("showMainMenu()");
  await key(app, "Period");
  assert.equal(app.runIn("__ticks"), 0, "frame advance must not step a game nobody can see");
  assert.equal(paused(app), true);
});

test("Space and Period still work in the game view", async () => {
  const app = await inGame(`
    globalThis.__ticks = 0;
    globalThis.Module = { _loop_tick: () => { __ticks++; } };
  `);
  await key(app, "Space");
  assert.equal(paused(app), true, "Space pauses");
  await key(app, "Period");
  assert.equal(app.runIn("__ticks"), 1, "Period steps a paused game one frame");
  await key(app, "Space");
  assert.equal(paused(app), false, "Space resumes");
});

// --- Clip export -------------------------------------------------------------

// Enough of the wasm clip ring and MediaRecorder for the export to arm (the
// clip-range tests' stubs).
const CLIP_STUBS = `
  globalThis.Module = {
    memory: { buffer: new ArrayBuffer(256 * 1024) },
    _wasm_native_fb_ptr: () => 16,
    _clip_scrub_generate: () => 40,
    _clip_scrub_thumb_w: () => 4,
    _clip_scrub_thumb_h: () => 3,
    _clip_scrub_thumbs_ptr: () => 0,
    _clip_scrub_frames_ago: (i) => 20 + i * 60,
    _clip_begin: (a, b) => a - b,
    _clip_abort: () => {},
  };
  globalThis.MediaRecorder = class {
    static isTypeSupported() { return true; }
    constructor() { this.state = "recording"; this.mimeType = "video/webm"; }
    start() {}
    stop() { this.state = "inactive"; }
  };
  canvasEl.captureStream = () => ({ addTrack() {}, getAudioTracks: () => [] });
`;

const exportClip = async (app) => {
  app.runIn("openClipScrubber()");
  await settle();
  await app.document.getElementById("clip-save").dispatch("click");
  assert.equal(app.runIn("clipReplayActive"), true, "the export armed");
  assert.equal(paused(app), false, "the replay runs whatever the game was doing");
  app.runIn("finishRetroClip(true)"); // the tick, once clip_tick reports the log exhausted
};

test("a clip exported from a paused game leaves it paused (bug_clip_export_drops_pause)",
  async () => {
    const app = await inGame(CLIP_STUBS);
    await app.document.getElementById("pause").dispatch("click");
    assert.equal(paused(app), true);
    await exportClip(app);
    assert.equal(paused(app), true, "the game the player paused must not carry on after the export");
    assert.equal(icon(app), "Resume");
  });

// RunPause.lean's loadRom is two events, its first segment (abortRetroClip)
// and its commit; an export can start between them, on the outgoing game.
test("a clip export started while a load is in flight does not run on into the new game",
  async () => {
    const app = await inGame(CLIP_STUBS + "Module.ccall = () => 0;");
    await app.document.getElementById("pause").dispatch("click");
    const loading = app.runIn(`loadRom("B.gba", "B.gba")`); // parked at its first await
    app.runIn("openClipScrubber()");
    app.document.getElementById("clip-save").dispatch("click");
    assert.equal(app.runIn("clipReplayActive"), true, "the export armed on the outgoing game");
    await loading;
    assert.equal(app.api.currentOriginalName, "B.gba");
    assert.equal(app.runIn("clipReplayActive"), false,
                 "a capture spanning the switch would splice two games");
    app.runIn("if (clipReplayActive) finishRetroClip(true)"); // the tick, when it ends
    assert.equal(paused(app), false, "the new game runs");
    assert.equal(icon(app), "Pause");
  });

test("a clip exported from a running game leaves it running", async () => {
  const app = await inGame(CLIP_STUBS);
  await exportClip(app);
  assert.equal(paused(app), false);
  assert.equal(icon(app), "Pause");
});

// --- The peer's pause in a rollback session ----------------------------------

const linked = () => inGame(`
  globalThis.__relayed = [];
  window.rbSendPause = (on) => __relayed.push(on);
  rollbackMode = true;
`);

test("the peer resuming under Report a Bug leaves the core frozen, and closing it resumes " +
     "(bug_remote_resume_under_report_*)", async () => {
  const app = await linked();
  app.runIn("window.applyRemotePause(true)");
  app.runIn("openReportModal()");
  app.runIn("window.applyRemotePause(false)");
  assert.equal(paused(app), true, "the core must not run under the report");
  assert.equal(icon(app), "Pause", "the button shows the run state closing the report gives back");
  app.runIn("closeReportModal()");
  assert.equal(paused(app), false, "closing the report follows the peer, who resumed");
  assert.equal(icon(app), "Pause");
  assert.deepEqual(JSON.parse(app.runIn("JSON.stringify(__relayed)")), [], "nothing echoes back");
});

test("the peer pausing under Report a Bug is what closing it gives back", async () => {
  const app = await linked();
  app.runIn("openReportModal()");
  app.runIn("window.applyRemotePause(true)");
  app.runIn("closeReportModal()");
  assert.equal(paused(app), true);
  assert.equal(icon(app), "Resume");
});

test("the peer pausing and resuming leaves a game on the home screen frozen " +
     "(bug_remote_resume_on_home_runs)", async () => {
  const app = await linked();
  app.runIn("showMainMenu()");
  app.runIn("window.applyRemotePause(true)");
  app.runIn("window.applyRemotePause(false)");
  assert.equal(paused(app), true, "the core must not run behind the library");
});

// --- The rest of the game keys on the home screen ----------------------------

// What each game key did: the hidden game's frames, the fast-forward and
// rewind holds, the state menu items' clicks; and whether the key event was
// swallowed (preventDefault), which the handler does exactly when it acts.
const withKeySpies = () => inGame(`
  globalThis.__ticks = 0;
  globalThis.Module = { _loop_tick: () => { __ticks++; } };
  globalThis.__saves = 0; globalThis.__loads = 0;
  saveStateItem.click = () => { __saves++; };  // what the keys call
  loadStateItem.click = () => { __loads++; };
  rewindOn = true;
  document.getElementById("canvas").toBlob = () => {}; // the screenshot's grab
`);
const press = async (app, code, extra = {}) => {
  let swallowed = false;
  await app.dispatchDoc("keydown", { code, target: app.document.body, repeat: false,
                                     preventDefault: () => { swallowed = true; }, ...extra });
  return swallowed;
};
const acted = (app) => app.runIn(
  "JSON.stringify({ ticks: __ticks, ff: kbFastForward, speed2x, rewind: kbRewindHeld, " +
  "slowMotion, saves: __saves, loads: __loads })");

test("on the home screen the game keys leave the hidden game alone", async () => {
  const app = await withKeySpies();
  app.runIn("showMainMenu()");
  const before = acted(app);
  for (const [code, extra] of [["Tab", {}], ["Tab", { shiftKey: true }], ["Backquote", {}],
                               ["Backquote", { shiftKey: true }], ["F8", {}], ["F9", {}]]) {
    const swallowed = await press(app, code, extra);
    assert.equal(swallowed, false, `${code} is the page's on the home screen (Tab moves focus)`);
  }
  assert.equal(acted(app), before, "no frame, speed, rewind, state load or screenshot");
  assert.equal(paused(app), true);
});

test("F5 on the home screen neither saves a state nor reloads the page", async () => {
  const app = await withKeySpies();
  app.runIn("showMainMenu()");
  const swallowed = await press(app, "F5");
  assert.equal(app.runIn("__saves"), 0, "no state saved from a game nobody can see");
  assert.equal(swallowed, true, "the browser's reload would drop the paused session");
});

test("in the game view the same keys act", async () => {
  const app = await withKeySpies();
  assert.equal(await press(app, "Tab"), true);
  assert.equal(app.runIn("kbFastForward"), true, "Tab holds fast-forward");
  await app.dispatchDoc("keyup", { code: "Tab", target: app.document.body });
  assert.equal(await press(app, "Backquote"), true);
  assert.equal(app.runIn("kbRewindHeld"), true, "Backquote holds rewind");
  await app.dispatchDoc("keyup", { code: "Backquote", target: app.document.body });
  assert.equal(await press(app, "F5"), true);
  assert.equal(app.runIn("__saves"), 1, "F5 saves a state");
  assert.equal(await press(app, "F8"), true);
  assert.equal(app.runIn("__loads"), 1, "F8 loads one");
  app.runIn("paused = true; globalThis.__fbReads = 0; " +
            "Module._wasm_native_fb_ptr = () => { __fbReads++; return 0; }");
  assert.equal(await press(app, "F9"), true);
  assert.equal(app.runIn("__fbReads"), 1, "F9 reads the console's own picture");
  assert.equal(app.runIn("__ticks"), 0, "...without stepping the paused game to get one");
});

// Tab is the fast-forward key in the game view, and the key grab
// preventDefaults it; the window-capture escape hatch stops Tab before both
// when the home screen is up, so Tab walks the library as on any page.
test("Tab on the home screen is the page's, before the key grab", async () => {
  const app = await loadApp();
  const tab = async () => {
    let stopped = false;
    const target = { tagName: "BODY", closest: () => null }; // not the chrome, no modal
    await app.dispatchWin("keydown", { code: "Tab", target,
                                       stopImmediatePropagation: () => { stopped = true; } });
    return stopped;
  };
  app.document.body.classList.remove("running");
  assert.equal(await tab(), true, "home screen: the grab never sees Tab");
  app.document.body.classList.add("running");
  assert.equal(await tab(), false, "in the game view Tab stays the game's (fast-forward)");
});

// A key no handler claimed still must not act on the page: go back a page
// (Backspace), reload it (F5, Ctrl+R), scroll or move focus, or press the
// control that has focus; a plain keydown of a printable key is let be.
test("the key grab: what a key left to the page may not do", async () => {
  const app = await loadApp();
  const target = { tagName: "BODY", closest: () => null };
  // The harness calls every window listener; a stopped event reaches no more.
  const prevented = async (type, code, extra = {}) => {
    let p = false, stopped = false;
    await app.dispatchWin(type, { code, target, ...extra,
                                  stopImmediatePropagation: () => { stopped = true; },
                                  preventDefault: () => { if (!stopped) p = true; } });
    return p;
  };
  const sample = async () => ({
    arrow: await prevented("keydown", "ArrowDown"),
    backspace: await prevented("keydown", "Backspace"),
    f2: await prevented("keydown", "F2"),
    ctrlChord: await prevented("keydown", "KeyR", { ctrlKey: true }),
    letterDown: await prevented("keydown", "KeyQ"),
    letterPress: await prevented("keypress", "KeyQ"),
    letterUp: await prevented("keyup", "KeyQ"),
    // A keyup whose keydown a handler before the grab took is let be.
    unseenUp: await prevented("keyup", "KeyW"),
  });
  const grabbed = { arrow: true, backspace: true, f2: true, ctrlChord: true,
                    letterDown: false, letterPress: true, letterUp: true, unseenUp: false };
  app.document.body.classList.add("running");
  assert.deepEqual(await sample(), grabbed, "the game view");
  app.document.body.classList.remove("running");
  assert.deepEqual(await sample(), { ...grabbed, ctrlChord: false },
                   "the home screen (Backspace would leave it), less the browser's chords");
});

// --- A picture flight's hold -------------------------------------------------
// A hero Resume or a launch from home holds the game (`paused`) for the
// ~460 ms its picture flies; that hold is not the player's pause, so a
// surface opened or a pause pressed during it must not take it for one.

const flying = async (extra = "") => {
  const app = await inGame(extra);
  app.runIn("holdForFlight()");
  assert.equal(paused(app), true, "the flight holds the game");
  return app;
};

test("Report a Bug opened mid-flight keeps the game frozen, and closing it runs it " +
     "(bug_overlay_in_flight_runs_behind, bug_overlay_in_flight_sticks_paused)", async () => {
  const app = await flying();
  app.runIn("openReportModal()");
  app.runIn("releaseFlight()");                      // the picture lands
  assert.equal(paused(app), true, "the game must not run behind the report");
  app.runIn("closeReportModal()");
  assert.equal(paused(app), false, "closing it gives back the player's choice: running");
  assert.equal(icon(app), "Pause");
});

test("Pause pressed mid-flight pauses, and the landing keeps it (bug_pause_in_flight_lost)",
  async () => {
    const app = await flying();
    await key(app, "Space");
    app.runIn("releaseFlight()");
    assert.equal(paused(app), true, "the player paused");
    assert.equal(icon(app), "Resume");
  });

test("Period mid-flight pauses rather than stepping the held game", async () => {
  const app = await flying(`
    globalThis.__ticks = 0;
    globalThis.Module = { _loop_tick: () => { __ticks++; } };
  `);
  await key(app, "Period");
  assert.equal(app.runIn("__ticks"), 0, "the first press is a pause, not a step");
  app.runIn("releaseFlight()");
  assert.equal(paused(app), true);
  assert.equal(icon(app), "Resume");
});

test("a file dropped while a clip records is refused (bug_drop_during_clip_export_loses_focus)",
  async () => {
    const app = await inGame("clipReplayActive = true;");
    await app.dispatchDoc("drop", { dataTransfer: { files: [{ name: "x.sav" }] } });
    assert.ok(app.toasts.includes("Finish or cancel the clip first"));
    assert.deepEqual(app.confirms, [], "no import (or its prompts) starts over the panel");
    assert.deepEqual(app.toasts, ["Finish or cancel the clip first"]);
  });

// --- Holds put on the game for the player ------------------------------------
// A lost controller's pause (`lostPadPaused`, undone by the game menu's
// MutationObserver) and an audio interruption's (`audioHold`, undone by the
// AudioContext's "running" statechange) play on only with nothing else
// holding the game; under a surface that does, closing it gives the game
// back as for one running when it opened, and on the home screen Resume does.

const held = (extra = "") => {
  observers.length = 0;
  return inGame("menuDropdown.hidden = true; paused = false;" + extra);
};
// The microtask after a task that changed menuDropdown's `hidden`: every
// observer of the menu runs, in the order they were made.
const menuMutated = (app) => {
  const menu = app.runIn("menuDropdown");
  for (const o of observers) if (o.target === menu) o.cb([{ target: menu }]);
};
const home = (app) => !app.runIn('document.body.classList.contains("running")');

test("the controller lost, then Main Menu: the game stays paused behind the home screen " +
     "(bug_lost_pad_home_runs_game)", async () => {
  const app = await held();
  app.runIn("stopForLostPad()");
  assert.equal(paused(app), true, "a lost controller stops the game");
  assert.equal(app.runIn("lostPadPaused"), true);
  menuMutated(app); // the menu it opened: nothing to give back yet
  app.runIn("document.getElementById('main-menu').click()");
  await settle();
  menuMutated(app); // showMainMenu hid the menu
  assert.equal(home(app), true, "the home screen is up");
  assert.equal(paused(app), true, "the game must not run behind the home screen");
  app.runIn("resumeGame()");
  assert.equal(paused(app), false, "Resume gives it back");
  assert.equal(icon(app), "Pause");
});

test("the controller lost, then the menu closed over the game: it plays on", async () => {
  const app = await held();
  app.runIn("stopForLostPad()");
  menuMutated(app);
  app.runIn("menuDropdown.hidden = true");
  menuMutated(app);
  assert.equal(paused(app), false);
  assert.equal(icon(app), "Pause");
});

const withAudio = async () => {
  const app = await held();
  await audioOn(app);
  app.runIn(`currentRomName = "rom.gba"; document.body.classList.add("running"); paused = false; 0`);
  return app;
};
const audio = (app, st) => app.runIn(`__ctxs[0].set("${st}")`);

test("audio interrupted and back with the game in view: it plays on", async () => {
  const app = await withAudio();
  audio(app, "interrupted");
  assert.equal(paused(app), true, "an interruption stops the game");
  assert.equal(icon(app), "Resume");
  audio(app, "running");
  assert.equal(paused(app), false);
  assert.equal(icon(app), "Pause");
});

test("audio interrupted, paused and resumed by the player, then back: the player's choice stands",
  async () => {
    const app = await withAudio();
    audio(app, "interrupted");
    await app.document.getElementById("pause").dispatch("click");
    await app.document.getElementById("pause").dispatch("click");
    assert.equal(paused(app), true, "paused again by the player");
    audio(app, "running");
    assert.equal(paused(app), true);
    assert.equal(icon(app), "Resume");
  });

test("audio interrupted, then Main Menu, then the audio back: the game stays paused " +
     "(bug_audio_hold_home_runs_game)", async () => {
  const app = await withAudio();
  audio(app, "interrupted");
  app.runIn("showMainMenu()");
  assert.equal(home(app), true);
  audio(app, "running");
  assert.equal(paused(app), true, "the game must not run behind the home screen");
  app.runIn("resumeGame()");
  assert.equal(paused(app), false, "Resume gives it back");
  assert.equal(icon(app), "Pause");
});

test("audio interrupted, Report a Bug, the audio back: frozen under the report, running once " +
     "it closes (bug_audio_hold_under_report, bug_audio_hold_report_sticks_paused)", async () => {
  const app = await withAudio();
  audio(app, "interrupted");
  app.runIn("openReportModal()");
  audio(app, "running");
  assert.equal(paused(app), true, "the game must not run behind the report");
  app.runIn("closeReportModal()");
  assert.equal(paused(app), false, "closing it gives the game back");
  assert.equal(icon(app), "Pause");
});

test("audio interrupted, the clip picker, the audio back: frozen under it, running once it closes",
  async () => {
    const app = await withAudio();
    app.runIn(CLIP_STUBS);
    audio(app, "interrupted");
    app.runIn("openClipScrubber()");
    await settle();
    audio(app, "running");
    assert.equal(paused(app), true, "the game must not run behind the picker");
    app.runIn("closeClipScrubber()");
    assert.equal(paused(app), false);
    assert.equal(icon(app), "Pause");
  });

test("audio interrupted during a clip export: the export runs on and leaves the game paused, " +
     "as the icon says (bug_audio_interrupt_export_label)", async () => {
  const app = await withAudio();
  app.runIn(CLIP_STUBS);
  app.runIn("openClipScrubber()");
  await settle();
  await app.document.getElementById("clip-save").dispatch("click");
  assert.equal(app.runIn("clipReplayActive"), true, "the export armed");
  audio(app, "interrupted");
  assert.equal(paused(app), false, "the replay runs on");
  app.runIn("finishRetroClip(true)");
  assert.equal(paused(app), true, "the export ends on the interruption's pause");
  assert.equal(icon(app), "Resume");
  audio(app, "running");
  assert.equal(paused(app), false, "and the audio back plays on");
  assert.equal(icon(app), "Pause");
});

test("audio interrupted and back during a clip export: the game runs when it ends", async () => {
  const app = await withAudio();
  app.runIn(CLIP_STUBS);
  app.runIn("openClipScrubber()");
  await settle();
  await app.document.getElementById("clip-save").dispatch("click");
  audio(app, "interrupted");
  audio(app, "running");
  app.runIn("finishRetroClip(true)");
  assert.equal(paused(app), false);
  assert.equal(icon(app), "Pause");
});
