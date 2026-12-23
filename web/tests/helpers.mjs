// Test harness: evaluates the real web/index.js in a node:vm context with
// stubbed browser globals (fake DOM, Map-backed fake IndexedDB, controllable
// fetch) and harvests its top-level functions from the global lexical scope.
// A browser global index.js newly touches at module scope must be stubbed
// here, or every web test dies with the same ReferenceError.

import { readFileSync } from "node:fs";
import vm from "node:vm";
import assert from "node:assert/strict";

// glpresent.js (createGlRenderer), saveimport.js, zipwrite.js, framegrid.js, settings.js and the DS
// helpers (nds/ndsutil.js, nds/ndsaudio.js) load before index.js in
// index.html, so they are prepended here too.
const SOURCE =
  readFileSync(new URL("../glpresent.js", import.meta.url), "utf8") + "\n" +
  readFileSync(new URL("../saveimport.js", import.meta.url), "utf8") + "\n" +
  readFileSync(new URL("../zipwrite.js", import.meta.url), "utf8") + "\n" +
  readFileSync(new URL("../framegrid.js", import.meta.url), "utf8") + "\n" +
  readFileSync(new URL("../storage.js", import.meta.url), "utf8") + "\n" +
  readFileSync(new URL("../recovery.js", import.meta.url), "utf8") + "\n" +
  readFileSync(new URL("../settings.js", import.meta.url), "utf8") + "\n" +
  readFileSync(new URL("../nds/ndsutil.js", import.meta.url), "utf8") + "\n" +
  readFileSync(new URL("../nds/ndsaudio.js", import.meta.url), "utf8") + "\n" +
  readFileSync(new URL("../index.js", import.meta.url), "utf8");

// --- Fake DOM ---------------------------------------------------------------

class FakeClassList {
  constructor() { this._set = new Set(); }
  add(...cs) { for (const c of cs) this._set.add(c); }
  remove(...cs) { for (const c of cs) this._set.delete(c); }
  toggle(c, force) {
    const on = force === undefined ? !this._set.has(c) : !!force;
    on ? this._set.add(c) : this._set.delete(c);
    return on;
  }
  contains(c) { return this._set.has(c); }
}

// The shape of `new ImageData(data, w, h)`.
class FakeImageData {
  constructor(data, width, height) {
    this.data = data;
    this.width = width;
    this.height = height;
  }
}

class FakeElement {
  constructor(tag = "div") {
    this.tagName = tag.toUpperCase();
    this.children = [];
    this.classList = new FakeClassList();
    this.style = { setProperty() {}, removeProperty() {} };
    this.attributes = {};
    this.dataset = {};
    this.hidden = false;
    this.disabled = false;
    this.textContent = "";
    this.value = "";
    this.title = "";
    this._listeners = {};
    this._innerHTML = "";
  }
  addEventListener(type, fn) { (this._listeners[type] ??= []).push(fn); }
  removeEventListener(type, fn) {
    this._listeners[type] = (this._listeners[type] || []).filter((f) => f !== fn);
  }
  async dispatch(type, ev = {}) {
    // Handlers registered for several event names branch on `type`.
    ev.type ??= type;
    ev.target ??= this;
    ev.preventDefault ??= () => {};
    ev.stopPropagation ??= () => {};
    for (const f of this._listeners[type] || []) await f(ev);
  }
  // Reparenting is real: a node appended elsewhere leaves where it was, and
  // knows where it is. index.js moves the brand between two slots and checks
  // parentElement, so a fake letting a node sit in two parents would hide that.
  _adopt(c) {
    if (c && c._parent && c._parent !== this) c._parent.removeChild(c);
    if (c && typeof c === "object") c._parent = this;
    return c;
  }
  get parentElement() { return this._parent ?? null; }
  appendChild(c) { this._adopt(c); this.children.push(c); return c; }
  append(...cs) { for (const c of cs) this.children.push(this._adopt(c)); }
  prepend(...cs) { this.children.unshift(...cs.map((c) => this._adopt(c))); }
  replaceChildren(...cs) { this.children = cs.map((c) => this._adopt(c)); }
  removeChild(c) {
    if (c && c._parent === this) c._parent = null;
    this.children = this.children.filter((x) => x !== c);
  }
  replaceChild(n, o) {
    const i = this.children.indexOf(o);
    if (i >= 0) this.children[i] = n; else this.children.push(n);
  }
  insertBefore(n) { this.children.unshift(n); return n; }
  remove() {}
  setAttribute(k, v) { this.attributes[k] = String(v); }
  removeAttribute(k) { delete this.attributes[k]; }
  getAttribute(k) { return k in this.attributes ? this.attributes[k] : null; }
  hasAttribute(k) { return k in this.attributes; }
  focus() {}
  click() { return this.dispatch("click"); }
  querySelectorAll() { return []; }
  querySelector() { return null; }
  getBoundingClientRect() {
    const b = this._box;
    if (!b) return { width: 0, height: 0, top: 0, left: 0, right: 0, bottom: 0, x: 0, y: 0 };
    return { width: b.w, height: b.h, top: b.y, left: b.x,
             right: b.x + b.w, bottom: b.y + b.h, x: b.x, y: b.y };
  }
  // Tests give an element a box with setBox(); without one it measures as
  // nothing, which is what the real code treats as "not on screen".
  setBox(x, y, w, h) { this._box = { x, y, w, h }; return this; }
  // Web Animations, enough of it: what was asked for, and whether it is still
  // attached. Nothing advances on its own - `finished` settles when a test
  // (or a cancel) says so.
  animate(frames, opts) {
    const a = {
      id: "",
      frames,
      opts,
      playState: "running",
      _resolve: null,
      _reject: null,
      cancel() {
        if (a.playState === "idle") return;
        a.playState = "idle";
        a._reject?.(new Error("cancelled"));
      },
      finish() {
        if (a.playState !== "running") return;
        a.playState = "finished";
        a._resolve?.(a);
      },
    };
    a.finished = new Promise((res, rej) => { a._resolve = res; a._reject = rej; });
    a.finished.catch(() => {});
    (this._anims ??= []).push(a);
    return a;
  }
  getAnimations() {
    return (this._anims || []).filter((a) => a.playState !== "idle");
  }
  // A recorder's view of a canvas (clip export, Record).
  captureStream() { return { addTrack() {}, getAudioTracks: () => [] }; }
  getContext() {
    // 2D-context stand-in: every method is a no-op except the two that are
    // read from (getImageData().data would otherwise be `undefined.data`).
    const self = this;
    return new Proxy({}, {
      get: (_t, p) => {
        if (p === "canvas") return self;
        if (p === "getImageData" || p === "createImageData") {
          return (...args) => {
            const w = args.length >= 4 ? args[2] : args[0];
            const h = args.length >= 4 ? args[3] : args[1];
            return new FakeImageData(new Uint8ClampedArray(Math.max(0, w * h) * 4),
                                     w, h);
          };
        }
        return () => undefined;
      },
    });
  }
  set innerHTML(v) { this._innerHTML = v; if (v === "") this.children = []; }
  get innerHTML() { return this._innerHTML; }
  // className and classList are two views of one set, as in a real DOM.
  set className(v) {
    this.classList._set = new Set(String(v).split(/\s+/).filter(Boolean));
  }
  get className() { return [...this.classList._set].join(" "); }
}

// --- Fake IndexedDB (Map-backed, real async request shape) ------------------

// A transaction with what dbMoveKeys depends on: `oncomplete` fires once
// every request issued on it (including from another request's onsuccess)
// has settled, and an abort rolls the store back. Writes hit the Map
// immediately (tests read it straight after awaiting dbPut); atomicity is an
// undo log. `state.idbFail(op, key)` makes that one request fail; return an
// Error to choose which one (the quota paths read `name`), or `true` for a
// generic failure.
const makeFakeTx = (store, state) => {
  let pending = 0;
  let settled = false;
  const undo = []; // [key, hadIt, previousValue], oldest first
  const tx = { error: null, abort: () => doAbort(null) };

  const doAbort = (err) => {
    if (settled) return;
    settled = true;
    tx.error = tx.error || err || null;
    for (let i = undo.length - 1; i >= 0; i--) {
      const [k, had, prev] = undo[i];
      had ? store.set(k, prev) : store.delete(k);
    }
    tx.onabort?.();
  };

  const req = (op, key, fn) => {
    const r = {};
    if (settled) return r; // post-abort requests are inert, as in a real tx
    pending++;
    queueMicrotask(() => {
      pending--;
      if (settled) return;
      const forced = state?.idbFail?.(op, key);
      if (forced) {
        r.error = forced instanceof Error
          ? forced : new Error(`fake IndexedDB failure: ${op} ${key}`);
        r.onerror?.();
        tx.error = r.error;
        tx.onerror?.();
        doAbort(r.error); // a failed request aborts its transaction
        return;
      }
      try { r.result = fn(); }
      catch (e) { r.error = e; r.onerror?.(); doAbort(e); return; }
      r.onsuccess?.(); // may issue further requests on this same transaction
      if (!pending && !settled) {
        // A commit can fail after every request has succeeded.
        const error = state?.idbCommitError?.(op, key);
        if (error) return doAbort(error);
        settled = true;
        tx.oncomplete?.();
      }
    });
    return r;
  };

  const remember = (k) => undo.push([k, store.has(k), store.get(k)]);

  tx.objectStore = () => ({
    get: (k) => req("get", k, () => store.get(k)),
    put: (v, k) => req("put", k, () => { remember(k); store.set(k, v); }),
    delete: (k) => req("delete", k, () => { remember(k); store.delete(k); }),
    // Ascending key order, as real IndexedDB.
    getAllKeys: () => req("getAllKeys", null, () => [...store.keys()].sort()),
  });
  return tx;
};

const makeFakeIndexedDB = (store, state) => ({
  open() {
    const req = {};
    queueMicrotask(() => {
      req.result = {
        objectStoreNames: { contains: () => true },
        createObjectStore() {},
        transaction: () => makeFakeTx(store, state),
      };
      req.onupgradeneeded?.();
      req.onsuccess?.();
    });
    return req;
  },
});

// --- Misc stubs -------------------------------------------------------------

class FakeFileReader {
  readAsArrayBuffer(file) {
    queueMicrotask(() => {
      this.result = file._bytes.buffer.slice(
        file._bytes.byteOffset, file._bytes.byteOffset + file._bytes.byteLength);
      for (const f of this._load || []) f();
    });
  }
  addEventListener(type, fn) { (this["_" + type] ??= []).push(fn); }
}

export const fakeFile = (name, bytes) => ({
  name, _bytes: bytes,
  arrayBuffer: async () => bytes.buffer.slice(bytes.byteOffset, bytes.byteOffset + bytes.byteLength),
});

// Emscripten-FS stand-in.
const makeFakeFS = () => {
  const files = new Map();
  return {
    files,
    open: (name) => ({ name, buf: [] }),
    write(stream, bytes) { files.set(stream.name, new Uint8Array(bytes)); },
    close() {},
    readFile(name) {
      if (!files.has(name)) throw new Error("ENOENT: " + name);
      return files.get(name);
    },
    unlink(name) { files.delete(name); },
  };
};

// --- App loader -------------------------------------------------------------

const PIN_TIMER_MS = 100;
// Every MutationObserver the app made and what it observes, so a test can
// deliver the mutation the DOM would (a test clears it before loadApp).
export const observers = [];

export const loadApp = async ({ localStorageSeed = {}, confirmResult = true,
                                touch = false, mediaDevices = true,
                                serviceWorker = false, htmlClasses = [],
                                history = false, meta = {},
                                sessionStorageSeed = {}, frameParent = null } = {}) => {
  const idb = new Map();          // the fake IndexedDB "blobs" store
  const fetchCalls = [];          // every fetch: { url, opts, method }
  const alerts = [];
  const toasts = [];              // every message the real app mounted in #toast
  const confirms = [];

  const state = {
    confirmResult,
    fetchImpl: async () => ({ ok: false, status: 599, text: async () => "", json: async () => ({}) }),
    // navigator.storage.persist() fake.
    persisted: false,
    persistGrant: true,
    persistCalls: 0,
    // matchMedia() queries that report matches:true; all others false.
    mediaMatches: {},
    // location.reload() call count (the SW update-flow tests' signal).
    reloads: 0,
    // registration.update() body; tests replace it to plant a worker.
    swUpdateImpl: async () => {},
  };

  // --- Fake service worker container (opt-in: loadApp({ serviceWorker })) ---
  // index.js guards its SW block with `"serviceWorker" in navigator`, so the
  // key exists only when asked for. `true` boots uncontrolled (first visit);
  // `{ controlled: true }` boots controlled. Workers are inert records: tests
  // flip `.state` and fire events themselves.
  const makeSWWorker = (state0 = "installed") => {
    const listeners = {};
    return {
      state: state0,
      messages: [], // every postMessage payload, e.g. {type:"skipWaiting"}
      postMessage(msg) { this.messages.push(msg); },
      addEventListener(type, fn) { (listeners[type] ??= []).push(fn); },
      removeEventListener(type, fn) {
        listeners[type] = (listeners[type] || []).filter((f) => f !== fn);
      },
      dispatch(type, ev = {}) { for (const f of (listeners[type] || []).slice()) f(ev); },
    };
  };
  let sw = null;
  if (serviceWorker) {
    const regListeners = {};
    const registration = {
      waiting: null,
      installing: null,
      unregisterCalls: 0,
      updateCalls: 0,
      addEventListener(type, fn) { (regListeners[type] ??= []).push(fn); },
      removeEventListener(type, fn) {
        regListeners[type] = (regListeners[type] || []).filter((f) => f !== fn);
      },
      dispatch(type, ev = {}) { for (const f of (regListeners[type] || []).slice()) f(ev); },
      async update() { this.updateCalls++; await state.swUpdateImpl(); },
      async unregister() { this.unregisterCalls++; return true; },
    };
    const containerListeners = {};
    const container = {
      controller: serviceWorker.controlled ? makeSWWorker("activated") : null,
      registerCalls: 0, // index.js registers once the core is in (registerServiceWorker)
      async register() { this.registerCalls++; return registration; },
      getRegistrations: async () => [registration],
      addEventListener(type, fn) { (containerListeners[type] ??= []).push(fn); },
      removeEventListener(type, fn) {
        containerListeners[type] = (containerListeners[type] || []).filter((f) => f !== fn);
      },
      dispatch(type, ev = {}) { for (const f of (containerListeners[type] || []).slice()) f(ev); },
    };
    // A handover as the page sees it: new controller, then controllerchange.
    sw = {
      registration, container, makeWorker: makeSWWorker,
      takeControl(worker = makeSWWorker("activated")) {
        container.controller = worker;
        container.dispatch("controllerchange");
      },
    };
  }

  const lsMap = new Map(Object.entries(localStorageSeed));
  const localStorage = {
    getItem: (k) => (lsMap.has(k) ? lsMap.get(k) : null),
    setItem: (k, v) => lsMap.set(k, String(v)),
    removeItem: (k) => lsMap.delete(k),
  };
  const ssMap = new Map(Object.entries(sessionStorageSeed));
  const sessionStorage = {
    getItem: (k) => (ssMap.has(k) ? ssMap.get(k) : null),
    setItem: (k, v) => ssMap.set(k, String(v)),
    removeItem: (k) => ssMap.delete(k),
  };

  const elements = new Map();
  // Document-level listeners are recorded so tests can dispatch to them.
  const docListeners = {};
  const document = {
    getElementById(id) {
      if (!elements.has(id)) elements.set(id, new FakeElement());
      return elements.get(id);
    },
    createElement: (tag) => new FakeElement(tag),
    querySelectorAll: () => [],
    // `meta`: what the deploy stamps into index.html's <meta name=...> tags.
    querySelector: (sel) => {
      const name = /^meta\[name="([^"]+)"\]$/.exec(sel)?.[1];
      return name && name in meta ? { getAttribute: (a) => (a === "content" ? meta[name] : null) } : null;
    },
    addEventListener(type, fn) { (docListeners[type] ??= []).push(fn); },
    removeEventListener(type, fn) {
      docListeners[type] = (docListeners[type] || []).filter((f) => f !== fn);
    },
    elementFromPoint: () => null,
    visibilityState: "visible",
    // Held at "loading" so index.js registers a DOMContentLoaded listener
    // (never fired) instead of auto-booting initStorage, which would race
    // the tests' explicit openDB/migrations/refreshHomeRecent.
    readyState: "loading",
    body: new FakeElement("body"),
    head: new FakeElement("head"),
    // htmlClasses: what index.html's head scripts would have put on <html>
    // before index.js runs (they are not evaluated here).
    documentElement: (() => {
      const el = new FakeElement("html");
      for (const c of htmlClasses) el.classList.add(c);
      return el;
    })(),
  };

  const sandbox = {
    // Host intrinsics so `instanceof Uint8Array` etc. match across realms.
    Uint8Array, ArrayBuffer, Blob, TextDecoder, TextEncoder,
    URLSearchParams, Response,
    Uint8ClampedArray, ImageData: FakeImageData,
    atob, btoa, performance,
    // `new Option(text, value)` fills the DS console-settings selects at
    // module scope (index.js "Console settings").
    Option: function Option(text = "", value = text) {
      const el = new FakeElement("option");
      el.textContent = String(text);
      el.value = String(value);
      return el;
    },
    // The page's timers are unref'd so the ones no test clears (a toast
    // fade, a sync debounce, a recorder's five-minute stop) cannot hold the
    // suite open at the end of a file. But an unref'd timer cannot keep
    // Node's loop alive, so a test that waits on one (the boot offer giving
    // up on the first pull; the yield between two games in the picture
    // batch) can see the loop drain: on CI the runner reports the await as a
    // promise that never resolved and cancels the rest of the file.
    //
    // So short one-shots stay ref'd. Every timer the page arms for itself is
    // 220 ms or more; only deliberate yields and waits a test shortens land
    // under the line, and a one-shot delays the exit by at most its own
    // delay. Intervals are never ref'd: one could hold the loop open forever.
    setTimeout: (fn, ms) => {
      const t = setTimeout(fn, ms);
      if (!((ms || 0) <= PIN_TIMER_MS)) t.unref?.();
      return t;
    },
    clearTimeout, // host
    setInterval: (fn, ms) => { const t = setInterval(fn, ms); t.unref?.(); return t; },
    clearInterval,
    queueMicrotask,
    // A message task (the picture batch's yield between slices), delivered
    // on a one-shot that stays ref'd, as the short timers above: a test can
    // wait on it, and nothing is left holding the loop open after.
    MessageChannel: class {
      constructor() {
        const port = () => ({
          onmessage: null, other: null,
          postMessage(data) { const o = this.other; setImmediate(() => o.onmessage?.({ data })); },
        });
        this.port1 = port();
        this.port2 = port();
        this.port1.other = this.port2;
        this.port2.other = this.port1;
      }
    },
    document,
    localStorage,
    sessionStorage,
    indexedDB: makeFakeIndexedDB(idb, state),
    fetch: (url, opts = {}) => {
      fetchCalls.push({ url: String(url), opts, method: opts.method || "GET" });
      return state.fetchImpl(url, opts);
    },
    location: { search: "", reload() { state.reloads++; } },
    navigator: {
      ...(sw ? { serviceWorker: sw.container } : {}),
      platform: "TestPlatform",
      // `touch` flips the module-scope `touchDevice` const (phone-only
      // affordances: tilt, camera flipping).
      maxTouchPoints: touch ? 5 : 0,
      userAgent: "node-test",
      // getUserMedia's existence is what the camera code reads as "a camera
      // is possible"; `mediaDevices: false` is the insecure-origin shape. It
      // never resolves: tests drive the state variables directly.
      ...(mediaDevices
        ? { mediaDevices: { getUserMedia: () => new Promise(() => {}),
                            enumerateDevices: async () => [] } }
        : {}),
      // Transient activation, read before opening the Drive popup; flip
      // isActive to false for the background-timer case.
      userActivation: { get isActive() { return state.userActivation !== false; } },
      storage: {
        estimate: async () => ({
          usage: 12345,
          quota: state.storageQuota ?? 4 * 1024 * 1024 * 1024,
        }),
        persisted: async () => state.persisted,
        persist: async () => { state.persistCalls++; return state.persistGrant; },
      },
    },
    // Evaluated at module scope, so a missing stub aborts every test.
    matchMedia: (query) => ({
      media: String(query),
      // Live, as a MediaQueryList is: a test can turn the device after load.
      get matches() { return !!state.mediaMatches[String(query)]; },
      onchange: null,
      addEventListener() {}, removeEventListener() {},
      addListener() {}, removeListener() {},
      dispatchEvent: () => false,
    }),
    // screen.orientation is subscribed at module scope (same rule as
    // matchMedia); `state.screenAngle` rotates the device.
    screen: {
      get orientation() {
        return {
          get angle() { return state.screenAngle || 0; },
          type: "portrait-primary",
          addEventListener() {}, removeEventListener() {},
          dispatchEvent: () => false,
        };
      },
      width: 390, height: 844,
    },
    // Node's URL (the app parses with it), minus real blob URLs.
    URL: class extends URL {
      static createObjectURL() { return "blob:fake"; }
      static revokeObjectURL() {}
    },
    ResizeObserver: class { observe() {} unobserve() {} disconnect() {} },
    // Observed at module scope; kept, with what each observes (observers).
    MutationObserver: class {
      constructor(cb) { this.cb = cb; }
      observe(target) { observers.push({ target, cb: this.cb }); }
      disconnect() {} takeRecords() { return []; }
    },
    FileReader: FakeFileReader,
    requestAnimationFrame: () => 0,
    cancelAnimationFrame() {},
    // The app calls neither: a test that sees one has found a regression.
    alert: (msg) => alerts.push(String(msg)),
    confirm: (msg) => { alerts.push("confirm(): " + msg); return false; },
    console: { log() {}, warn() {}, error() {}, info() {}, debug() {} },
    FS: makeFakeFS(),
    caches: { keys: async () => [], delete: async () => true },
  };
  // Window-level listeners are recorded, like document's.
  const winListeners = {};
  sandbox.addEventListener = (type, fn) => { (winListeners[type] ??= []).push(fn); };
  sandbox.removeEventListener = (type, fn) => {
    winListeners[type] = (winListeners[type] || []).filter((f) => f !== fn);
  };
  // updateCanvasScaling reads stage padding via getComputedStyle; NaN
  // paddings are tolerated (the canvas just gets no explicit size).
  sandbox.getComputedStyle = () =>
    new Proxy({}, { get: (_t, p) => (p === "getPropertyValue" ? () => "" : "0") });
  // --- Fake session history (opt-in: loadApp({ history: true })) ------------
  // index.js gives Settings an address only where there is a history to
  // push to, so the key exists only when asked for. `hist.entries[hist.i]` is
  // the entry showing; a traversal (go/back) fires popstate on a microtask,
  // as a browser fires it after the call returns.
  const hist = { entries: [{ state: null, url: "/" }], i: 0 };
  if (history) {
    const show = () => {
      const url = hist.entries[hist.i].url;
      const at = url.indexOf("#");
      sandbox.location.hash = at < 0 ? "" : url.slice(at);
    };
    sandbox.location.pathname = "/";
    sandbox.location.hash = "";
    sandbox.history = {
      get state() { return hist.entries[hist.i].state; },
      get length() { return hist.entries.length; },
      pushState(state, _title, url) {
        hist.entries.splice(hist.i + 1);
        hist.entries.push({ state, url: String(url) });
        hist.i++;
        show();
      },
      replaceState(state, _title, url) {
        hist.entries[hist.i] = { state, url: String(url) };
        show();
      },
      go(n) {
        hist.i = Math.max(0, Math.min(hist.entries.length - 1, hist.i + n));
        show();
        queueMicrotask(() => { for (const f of (winListeners.popstate || []).slice()) f({}); });
      },
      back() { this.go(-1); },
      forward() { this.go(1); },
    };
  }
  sandbox.devicePixelRatio = 1;
  sandbox.innerWidth = 1024;
  sandbox.innerHeight = 768;
  sandbox.window = sandbox;
  sandbox.self = sandbox;
  // The top window unless `frameParent` (a fake window) frames the page.
  sandbox.parent = frameParent ?? sandbox;
  sandbox.top = frameParent?.top ?? sandbox;
  sandbox.globalThis = sandbox;

  // --- Toast observation ----------------------------------------------------
  // #toast is a stack (pushToast prepends one .toast-item per message), so
  // the observation point is a pill being mounted. Wired before index.js is
  // evaluated so early-boot toasts are recorded too.
  const toastEl = document.getElementById("toast");
  const toastMsgOf = (node) => {
    const span = (node.children || []).find((c) => c.classList?.contains("toast-msg"));
    if (!span) {
      // Loud: a changed toast DOM shape must not silently empty every
      // toast assertion in the suite.
      throw new Error(
        "web/tests/helpers.mjs: a <" + node.tagName + "> was mounted into " +
        "#toast with no .toast-msg child. The toast DOM shape in " +
        "web/index.js changed and this harness can no longer see what the " +
        "app shows. Update toastMsgOf to match before trusting any test " +
        "that asserts on `toasts`.");
    }
    return String(span.textContent);
  };
  for (const method of ["prepend", "append", "appendChild"]) {
    const real = toastEl[method].bind(toastEl);
    toastEl[method] = (...cs) => {
      for (const c of cs) toasts.push(toastMsgOf(c));
      return real(...cs);
    };
  }
  // The app's one question (index.js askConfirm): recorded as it opens and
  // answered at once from state.confirmResult; null leaves it open for the
  // test to press a button.
  const confirmEl = document.getElementById("confirm-modal");
  const confirmOpen = confirmEl.classList.add.bind(confirmEl.classList);
  confirmEl.classList.add = (...cs) => {
    confirmOpen(...cs);
    if (!cs.includes("open")) return;
    const said = (id) => String(document.getElementById(id).textContent);
    confirms.push([said("confirm-title"), said("confirm-text"), said("confirm-note")].filter(Boolean).join(" "));
    if (state.confirmResult === null) return;
    const answer = state.confirmResult ? "confirm-ok" : "confirm-cancel";
    queueMicrotask(() => document.getElementById(answer).dispatch("click"));
  };
  // On screen now (vs `toasts`, the history); .leaving pills are retired.
  const liveToasts = () =>
    toastEl.children
      .filter((c) => !c.classList.contains("leaving"))
      .map(toastMsgOf);

  const context = vm.createContext(sandbox);
  try {
    vm.runInContext(SOURCE, context, { filename: "web/index.js" });
  } catch (e) {
    // A browser global newly touched at module scope aborts the eval for
    // every test; say what to do.
    const missing = /^(\w+) is not defined$/.exec(e?.message || "")?.[1];
    if (missing) {
      const message =
        `${e.message} — web/index.js uses the browser global \`${missing}\` ` +
        `at module scope, but the node:vm sandbox in web/tests/helpers.mjs ` +
        `does not stub it. Add a \`${missing}\` stub to \`sandbox\` there.`;
      // The reporter prints .stack, so rewrite both.
      const frames = String(e.stack || "").split("\n").slice(1).join("\n");
      e.message = message;
      e.stack = `${e.name}: ${message}\n${frames}`;
    }
    // What the page shows when it stopped (the framing check).
    e.document = document;
    throw e;
  }

  // A refused Drive request is tried again after 0.5-2 s (driveRetryWait).
  // Here 1 ms: a wait past PIN_TIMER_MS does not hold the event loop, and a
  // test waiting on one could see node exit under it.
  vm.runInContext("driveRetryMs = 1", context);

  // Scripts run in the same context share the global lexical environment,
  // so index.js's const/let bindings are visible here.
  const api = vm.runInContext(`({
    openDB, dbGet, dbPut, dbDelete, dbKeys,
    migrateFromLocalStorage, migrateRecentFormat,
    romKey, artKey, stateKey, linkSaveKey, stripExt, formatBytes,
    dbMoveKeys, allPerGameKeys, perGameKeys, libraryNames,
    splitRomName, renameFullName, renameNameError, renameInventory,
    renameInventoryLines, renameGame, openRenameModal, RENAME_MAX_LEN,
    getRecentMeta, getRomBytes, getRomArt,
    addRecentRom, bumpRecentIndex, touchRecent, romBudget,
    ROM_BUDGET_SHARE, ROM_BUDGET_MIN, ROM_BUDGET_MAX,
    evictLocalRom, enforceRomBudget, noteRomSize, updateStorageInfo,
    romsWithSaveData, deleteSaveData, adoptSaveOnlyGames, isRomLoaded,
    persistSave, restoreSave,
    parseDriveFileName, driveFetch, driveListAll,
    driveUploadFile, driveDownload,
    localSyncFiles, mergeLibrary, syncActive, loadSyncState,
    applyRemoteRename, hasAnyLocalRecord, driveRenameFile,
    markUpload, markDelete, markGameUpload, flushSync, pullSync, syncPollTick,
    downloadGame, removeGameFromDevice,
    deleteGameEverywhere, resetGameSaves, queueSaveDataDeletes,
    get syncState() { return syncState; },
    set syncState(v) { syncState = v; },
    setSaveHookUrl, loadSaveHook, SAVE_HOOK_FILE,
    cleanStateMeta, claimRomName,
    get saveHook() { return saveHook; },
    applyImportedState, applyStateBytes, stateRejectMessage, looksLikeStateFile,
    refreshHomeRecent, handleRomFile, loadRom,
    setRomsSort, sortRoms, applyLibFilter, renderLibChips, libSearchMatch, libFold,
    openTileMenu, closeTileMenu, gameFlags, driveHasRom, tileMenuEntries,
    sessionMenuEntries, setHeroShown, setBrandP, syncBrand, flyBrand,
    BRAND_FLY_ID, BRAND_MOVE_MS,
    get brandP() { return brandP; },
    LONG_PRESS_MS,
    get tileMenuFor() { return tileMenuFor; },
    get syncDownloading() { return syncDownloading; },
    get romsSort() { return romsSort; },
    get libFilter() { return libFilter; },
    maybeOfferThumbnails, runThumbnailBatch, cancelThumbnailRun, thumbsCandidates,
    offerThumbnailsAfterBoot,
    openThumbsRun,
    THUMBS_OFFER_KEY, THUMBS_RESUME_FRAMES, THUMBS_BOOT_FRAMES,
    looksLikeValidRom, closeRomWarnModal,
    serializeCheats, parseCheats, validateCheat, applyCheats, restoreCheats,
    renderCheatList,
    get cheatList() { return cheatList; },
    set cheatList(v) { cheatList = v; },
    get currentRomName() { return currentRomName; },
    set currentRomName(v) { currentRomName = v; },
    get currentOriginalName() { return currentOriginalName; },
    set currentOriginalName(v) { currentOriginalName = v; },
    get gdriveToken() { return gdriveToken; },
    set gdriveToken(v) { gdriveToken = v; },
    get gdriveTokenExp() { return gdriveTokenExp; },
    set gdriveTokenExp(v) { gdriveTokenExp = v; },
    set gisScriptPromise(v) { gisScriptPromise = v; },
    driveTokenStale, renewDriveToken, armDriveRenewOnGesture,
    driveLinked, driveEnrolled, adoptDriveAccount, gdriveSignOut, gdriveSignOutEverywhere, gdriveFetchEmail,
    gdriveAcquireToken, ensureDriveSignedIn, gdriveConnect,
    driveRefreshSilently, driveCodeGrant, probeDriveBroker, driveWantsUpgrade,
    driveBrokerBase,
    get driveBrokerRetryAt() { return driveBrokerRetryAt; },
    set driveBrokerRetryAt(v) { driveBrokerRetryAt = v; },
    get driveBrokerOk() { return driveBrokerOk; },
    set driveBrokerOk(v) { driveBrokerOk = v; },
    get driveBrokerProbedAt() { return driveBrokerProbedAt; },
    set driveBrokerProbedAt(v) { driveBrokerProbedAt = v; },
    refreshSyncStatus, resumeDriveOnBoot,
    get gdriveEmail() { return gdriveEmail; },
    set gdriveEmail(v) { gdriveEmail = v; },
    get syncStatus() { return syncStatus; },
    DRIVE_RENEW_LEAD_MS, DRIVE_RENEW_MAX_FAILS,
    get driveRenewFails() { return driveRenewFails; },
    set driveRenewFails(v) { driveRenewFails = v; },
    get rollbackMode() { return rollbackMode; },
    set rollbackMode(v) { rollbackMode = v; },
    get linkMode() { return linkMode; },
    set linkMode(v) { linkMode = v; },
    get linkRomEntry() { return linkRomEntry; },
    set linkRomEntry(v) { linkRomEntry = v; },
    storePrint, loadPrinterPhotos, refreshPrintsMenuItem, openPrintsModal,
    closePrintsModal, PRINTER_PHOTOS_KEY, PRINTER_DOTS_KEY,
    get printerPhotos() { return printerPhotos; },
    set printerPhotos(v) { printerPhotos = v; },
    get photoDots() { return photoDots; },
    GB_DEFAULT_SHADES, GB_THEME_PALETTES, THEME_NAMES, SETTINGS_KEYS,
    gbPaletteColors, loadGbPalette, resetGbPalette, resetAllSettings,
    detectMonoPanel, isMonoPanelRom, applyTheme, currentThemeName,
    pictureShades, dmgShadeRgb,
    get gbPaletteMode() { return gbPaletteMode; },
    set gbPaletteMode(v) { gbPaletteMode = v; },
    get gbPaletteCustom() { return gbPaletteCustom; },
    set gbPaletteCustom(v) { gbPaletteCustom = v; },
    get gbMonoPanel() { return gbMonoPanel; },
    set gbMonoPanel(v) { gbMonoPanel = v; },
    get runaheadFrames() { return runaheadFrames; },
    setGbPaletteMode, setRunahead,
  })`, context);

  await api.openDB();

  // No wasm runtime initializes in the vm; launch paths await it, so mark
  // it ready. Storage too: the database is open (above), and a picked or
  // dropped file waits on storageReady before it goes into the library.
  vm.runInContext("markRuntimeReady(); storageReadyResolve()", context);

  const dispatchDoc = async (type, ev = {}) => {
    ev.type ??= type;
    ev.preventDefault ??= () => {};
    ev.stopPropagation ??= () => {};
    ev.stopImmediatePropagation ??= () => {};
    for (const f of docListeners[type] || []) await f(ev);
  };

  const dispatchWin = async (type, ev = {}) => {
    ev.type ??= type;
    ev.preventDefault ??= () => {};
    ev.stopPropagation ??= () => {};
    for (const f of (winListeners[type] || []).slice()) await f(ev);
  };

  return {
    api, context, idb, fetchCalls, alerts, confirms, toasts, liveToasts, toastEl,
    sw, document, elements, localStorage, lsMap, sessionStorage, sandbox, state, hist,
    docListeners, dispatchDoc, winListeners, dispatchWin,
    setFetch: (fn) => { state.fetchImpl = fn; },
    setConfirmResult: (v) => { state.confirmResult = v; },
    runIn: (code) => vm.runInContext(code, context),
  };
};

export const jsonRes = (obj, status = 200) => ({
  ok: status >= 200 && status < 300,
  status,
  json: async () => obj,
  text: async () => JSON.stringify(obj),
  arrayBuffer: async () => new ArrayBuffer(0),
});

export const bytesRes = (bytes, status = 200) => ({
  ok: status >= 200 && status < 300,
  status,
  json: async () => ({}),
  text: async () => "",
  arrayBuffer: async () =>
    bytes.buffer.slice(bytes.byteOffset, bytes.byteOffset + bytes.byteLength),
});

// The grid's first cell is the "Load a game" add tile, which has no
// .home-tile class so the count, the filter and the "No games match" note
// can skip it. Tests that walk the grid want this, not .children.
export const gameTiles = (app) =>
  app.document.getElementById("home-recent").children
     .filter((t) => t.classList.contains("home-tile"));

export const u8 = (...vals) => new Uint8Array(vals);

export const settle = () => new Promise((r) => setTimeout(r, 0));

// The page's AudioContext made, as iOS Safari's: `__ctxs[0].set(state)` fires
// the "statechange" listener initAudio adds (inside Module.onRuntimeInitialized,
// on the first gesture). The game state is the caller's to set again after.
export const withAudio = async (app) => {
  app.runIn(`
    globalThis.__ctxs = [];
    globalThis.AudioContext = class {
      constructor() { this.state = "running"; this.l = []; this.currentTime = 0;
                      this.destination = {}; this.sampleRate = 48000; __ctxs.push(this); }
      addEventListener(t, f) { if (t === "statechange") this.l.push(f); }
      removeEventListener() {}
      createGain() { return { gain: { value: 1 }, connect() {}, disconnect() {} }; }
      createBiquadFilter() { return { frequency: { value: 0 }, Q: { value: 0 }, connect() {}, disconnect() {} }; }
      createBuffer() { return {}; }
      createBufferSource() { return { connect() {}, start() {}, playbackRate: { value: 1 } }; }
      createMediaStreamDestination() { return { stream: { getAudioTracks: () => [] } }; }
      resume() { return Promise.resolve(); }
      suspend() { return Promise.resolve(); }
      set(st) { this.state = st; for (const f of this.l) f(); }
    };
    globalThis.Audio = class { constructor() { this.paused = true; } play() { return Promise.resolve(); } };
    storageReadyResolve();
    0`);
  await app.runIn("Module.onRuntimeInitialized()").catch(() => {});
  await app.dispatchDoc("click", { target: app.document.body }); // resumeAudio -> initAudio
  assert.ok(app.runIn("__ctxs.length") >= 1, "the page made its AudioContext");
};

// Deep equality tolerant of vm-realm prototypes (assert.deepStrictEqual
// rejects the context's Object.prototype).
export const eq = (actual, expected, msg) =>
  assert.deepStrictEqual(structuredClone(actual), structuredClone(expected), msg);
