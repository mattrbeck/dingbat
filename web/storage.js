// --- IndexedDB storage ---

const DB_NAME = "dingbat";
const DB_VERSION = 1;
let db = null;

const openDB = () => new Promise((resolve, reject) => {
  let req = indexedDB.open(DB_NAME, DB_VERSION);
  req.onupgradeneeded = () => {
    let d = req.result;
    if (!d.objectStoreNames.contains("blobs")) d.createObjectStore("blobs");
  };
  req.onsuccess = () => { db = req.result; resolve(db); };
  req.onerror = () => reject(req.error);
});

// The boot's reads, in one transaction. initStorage reads two dozen
// settings one after another before the library can render, and each read
// in a transaction of its own is a round trip to the browser's storage
// process (WebKit's is a separate process: ~2 ms apiece on a Mac, several
// on a phone). prefetchBootReads asks for them all at once; dbGet hands
// each one out once, and a write to a key drops it - so what comes back is
// what a read of its own would have seen. initStorage drops the rest once
// the library's first render has its list (web/tests/boot-reads.test.mjs
// holds this list to the reads the boot makes).
const BOOT_READ_KEYS = [
  "keybindings", "large-controls", "landscape-buttons", "opaque-controls",
  "hide-touch-on-gamepad", "input-display", "control-style", "joystick-mode",
  "nds-layout", "nds-display", "library-open", "runahead", "audio",
  "colorCorrect", "system", "save-hook", "video", "gb-palette", "prints",
  "prints-seen", "gdrive_sync", "crashes", "playing", "roms_sort", "recent",
];
/** @type {Map<string, any> | null} */
let bootReads = null;
const prefetchBootReads = () => new Promise((resolve) => {
  const got = new Map();
  let tx;
  try { tx = db.transaction("blobs", "readonly"); } catch { resolve(); return; }
  const store = tx.objectStore("blobs");
  for (const k of BOOT_READ_KEYS) {
    const req = store.get(k);
    req.onsuccess = () => got.set(k, req.result ?? null);
  }
  // A failed prefetch costs nothing: every read goes to the store as before.
  tx.oncomplete = () => { bootReads = got; resolve(); };
  tx.onerror = tx.onabort = () => resolve();
});
const forgetBootRead = (key) => { bootReads?.delete(key); };

const dbGet = (key) => new Promise((resolve, reject) => {
  if (bootReads?.has(key)) {
    const v = bootReads.get(key);
    bootReads.delete(key);
    resolve(v);
    return;
  }
  let tx = db.transaction("blobs", "readonly");
  let req = tx.objectStore("blobs").get(key);
  req.onsuccess = () => resolve(req.result ?? null);
  req.onerror = () => reject(req.error);
});

const dbPut = (key, value) => new Promise((resolve, reject) => {
  forgetBootRead(key);
  let tx = db.transaction("blobs", "readwrite");
  let req = tx.objectStore("blobs").put(value, key);
  // Only the transaction can confirm that the write committed.
  tx.oncomplete = () => resolve();
  req.onerror = () => reject(req.error);
  tx.onabort = () => reject(tx.error || req.error || new Error("Write aborted"));
});

const dbDelete = (key) => new Promise((resolve, reject) => {
  forgetBootRead(key);
  let tx = db.transaction("blobs", "readwrite");
  let req = tx.objectStore("blobs").delete(key);
  tx.oncomplete = () => resolve();
  req.onerror = () => reject(req.error);
  tx.onabort = () => reject(tx.error || req.error || new Error("Delete aborted"));
});

const dbKeys = () => new Promise((resolve, reject) => {
  let tx = db.transaction("blobs", "readonly");
  let req = tx.objectStore("blobs").getAllKeys();
  req.onsuccess = () => resolve(req.result || []);
  req.onerror = () => reject(req.error);
});

// Read a record and replace it in one readwrite transaction, so nothing
// written between the read and the write is lost. `fn` runs synchronously on
// the stored value and returns the new one, or undefined to leave it.
// Resolves whether it wrote.
const dbUpdate = (key, fn) => new Promise((resolve, reject) => {
  forgetBootRead(key);
  let tx = db.transaction("blobs", "readwrite");
  let store = tx.objectStore("blobs");
  let wrote = false;
  let req = store.get(key);
  req.onsuccess = () => {
    let next = fn(req.result ?? null);
    if (next === undefined) return;
    store.put(next, key);
    wrote = true;
  };
  tx.oncomplete = () => resolve(wrote);
  tx.onerror = () => reject(tx.error);
  tx.onabort = () => reject(tx.error);
});

// Move keys and write unrelated records in one readwrite transaction (a
// game rename: a half-finished one would orphan a save from its ROM).
// `pairs` is [[from, to], ...]; an empty `from` is skipped. An occupied
// `to` aborts the whole transaction (collisions are refused, never merged)
// unless `skipCollisions`, in which case that pair is left in place and
// reported. `puts` is [[key, value], ...] in the same transaction.
// Resolves { moved, skipped }.
const dbMoveKeys = (pairs, puts = [], { skipCollisions = false } = {}) =>
  new Promise((resolve, reject) => {
  bootReads = null;
  let tx = db.transaction("blobs", "readwrite");
  let store = tx.objectStore("blobs");
  let moved = [];
  let skipped = [];
  let failure = null;
  const fail = (msg) => {
    if (failure) return;
    failure = new Error(msg);
    try { tx.abort(); } catch {}
  };
  for (let [from, to] of pairs) {
    // Read the destination inside the transaction so the guard sees the same
    // snapshot the writes land in.
    let dest = store.get(to);
    dest.onsuccess = () => {
      if (failure) return;
      if (dest.result !== undefined && dest.result !== null) {
        if (!skipCollisions) {
          fail("Something is already stored under that name (" + to + ").");
          return;
        }
        let src = store.get(from);
        src.onsuccess = () => {
          if (!failure && src.result !== undefined && src.result !== null) {
            skipped.push([from, to]);
          }
        };
        return;
      }
      // Issued from a request callback to stay inside the transaction; an
      // `await` here would end it.
      let src = store.get(from);
      src.onsuccess = () => {
        if (failure) return;
        if (src.result === undefined || src.result === null) return;
        store.put(src.result, to);
        store.delete(from);
        moved.push([from, to]);
      };
    };
  }
  for (let [k, v] of puts) store.put(v, k);
  tx.oncomplete = () => resolve({ moved, skipped });
  tx.onabort = () => reject(failure || tx.error || new Error("The move was rolled back."));
  tx.onerror = () => reject(failure || tx.error || new Error("The move failed."));
});

// Read a game's recovery files at one consistent point, even during a sync.
// An aborted transaction must never produce a partial download.
// With a callback, read and conditionally write under the same lock.
// The callback must be synchronous so any writes join this transaction.
const dbSnapshot = (keys, update = null) => new Promise((resolve, reject) => {
  if (update) bootReads = null;
  const tx = db.transaction("blobs", update ? "readwrite" : "readonly");
  const store = tx.objectStore("blobs");
  const values = new Map();
  let remaining = keys.length;
  let result;
  tx.oncomplete = () => resolve(update ? result : values);
  tx.onabort = () => reject(tx.error || new Error("Storage transaction aborted"));
  for (const key of keys) {
    const req = store.get(key);
    req.onsuccess = () => {
      values.set(key, req.result);
      if (--remaining || !update) return;
      try { result = update(values, store); }
      catch (err) { tx.abort(); reject(err); }
    };
  }
});

// Check the ROM and every progress key under the same write lock as the
// restore. A sync or another tab may have written while the picker was open.
const dbRestoreProgress = (rom, matches, emptyKeys, puts) => new Promise((resolve, reject) => {
  bootReads = null;
  const tx = db.transaction("blobs", "readwrite");
  const store = tx.objectStore("blobs");
  let conflict = false;
  tx.oncomplete = () => resolve(true);
  tx.onabort = () => conflict ? resolve(false) : reject(tx.error || new Error("Restore aborted"));
  for (const key of [rom, ...emptyKeys]) {
    const req = store.get(key);
    req.onsuccess = () => {
      if (key === rom ? !matches(req.result) : req.result != null) {
        conflict = true;
        tx.abort();
      }
    };
  }
  // Requests run in order. Abort on a synchronous clone error too.
  try {
    for (const [key, value] of puts) store.put(value, key);
  } catch (err) {
    tx.abort();
    reject(err);
  }
});
