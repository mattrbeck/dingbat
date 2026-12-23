// Save Center, Export and backup all use the same inventory. A checkpoint
// slot can be recycled, so a matching index entry alone is insufficient.
const recoveryInventory = async (name, includeRom = false) => {
  const slots = Array.from({ length: NUM_STATE_SLOTS }, (_, i) => slotStateKey(name, i));
  const data = await dbSnapshot([linkSaveKey(name, 0), linkSaveKey(name, 1), keptSaveKey(name),
    ...slots, ...slots.map((_, i) => slotMetaKey(name, i)), autoStateKey(name),
    sessionPicKey(name), ...ckptKeys(name), ...(includeRom ? [romKey(name)] : [])]);
  const base = exportSafeName(stripExt(name) || name);
  const files = [];
  const add = (path, value, meta) => {
    const bytes = exportBytes(value);
    if (bytes?.length) files.push({ path, data: bytes, ...meta });
    return bytes?.length || 0;
  };
  const save = data.get(linkSaveKey(name, 0));
  const size = add(base + ".sav", save, { kind: "battery", player: 0 });
  const secondSize = add(base + " (Player 2).sav", data.get(linkSaveKey(name, 1)), { kind: "battery", player: 1 });
  const previous = keptOffer(data.get(keptSaveKey(name)));
  if (previous) add("Previous/" + base + ".sav", previous.data, { kind: "previous",
    why: previous.why || "deleted", at: previous.at, del: previous.del, kept: previous.kept });
  let manual = 0;
  slots.forEach((key, i) => {
    const meta = cleanStateMeta(data.get(slotMetaKey(name, i)));
    if (add("States/" + (i ? "Slot " + i : "Quick") + ".state", data.get(key),
      { kind: "slot", slot: i, ts: meta.ts, thumb: meta.thumb })) manual++;
  });
  const auto = data.get(autoStateKey(name));
  const picture = data.get(sessionPicKey(name));
  const idx = data.get(ckptIndexKey(name));
  const entries = Array.isArray(idx?.list) ? [...idx.list].sort(newestFirst) : [];
  const session = exportBytes(auto?.bytes);
  const sessionMeta = { kind: "session", ts: auto?.ts, play: auto?.play ?? entries[0]?.play ?? 0,
    saveSig: auto?.saveSig, pic: picture?.ts === auto?.ts ? picture?.blob : null };
  const sessionFile = add("Timeline/Session.state", session, sessionMeta) ? files.at(-1) : null;
  for (const e of entries) {
    const rec = data.get(ckptKey(name, e.slot));
    const bytes = exportBytes(rec?.bytes);
    if (!bytes?.length || rec.ts !== e.ts) continue;
    // The session usually duplicates the latest checkpoint, but a timestamp
    // alone does not prove two records contain the same state.
    if (sessionFile && session.length === bytes.length && rec.ts === auto.ts &&
        bytes.every((b, i) => b === session[i])) {
      sessionFile.sharedSlot = e.slot;
      sessionFile.pic ??= rec.pic;
      continue;
    }
    add("Timeline/" + exportStamp(rec.ts) + " (" + e.slot + ").state", rec.bytes,
      { kind: "checkpoint", slot: e.slot, ts: rec.ts, play: rec.play, saveSig: rec.saveSig, pic: rec.pic });
  }
  const sig = sigOfSave(save);
  const kept = keptVersion(data.get(keptSaveKey(name)));
  const moments = files.filter(f => f.kind === "session" || f.kind === "checkpoint")
    .map(({ data, ...m }) => ({ ...m, expected: { sig, kept, state: saveSignature(data) } }))
    .sort((a, b) => b.ts - a.ts);
  return { moments, files, size, secondSize, manual, sig, previous, rom: exportBytes(data.get(romKey(name))?.data) };
};

const momentKey = (name, m) => m.kind === "session" ? autoStateKey(name) : ckptKey(name, m.slot);
const keptVersion = rec => rec ? JSON.stringify([rec.kept, rec.del, rec.at, rec.why, sigOfSave(rec.data)]) : null;

// The last read before boot. If another writer changed the selection or
// either save since it was displayed, stop before replacing anything.
const prepareMoment = (name, m) => {
  const key = momentKey(name, m);
  const battery = linkSaveKey(name, 0);
  const old = keptSaveKey(name);
  const index = ckptIndexKey(name);
  return dbSnapshot([key, index, battery, old], (data, store) => {
    const rec = data.get(key);
    const bytes = exportBytes(rec?.bytes);
    if (rec?.ts !== m.ts || !bytes?.length) return null;
    if (m.kind === "checkpoint" && !data.get(index)?.list?.some(
      e => e.slot === m.slot && e.ts === m.ts)) return null;
    const save = data.get(battery);
    const prev = data.get(old);
    const sig = sigOfSave(save);
    const seen = m.expected;
    if (seen && (seen.sig !== sig || seen.kept !== keptVersion(prev) ||
        seen.state !== saveSignature(bytes) || rec.saveSig !== m.saveSig)) return null;
    if (currentOriginalName === name && currentRomName && liveSaveSig() !== sig)
      throw new Error("Unstored battery");
    let replacement;
    if (save?.length && rec.saveSig !== sig) {
      const now = Date.now();
      replacement = { data: new Uint8Array(save), at: now, del: now,
        kept: Math.max(now, (prev?.kept || 0) + 1), why: "replaced" };
      store.put(replacement, old);
    }
    return { save, bytes, prev, replacement };
  });
};

const finishMoment = async (name, prepared, applied) => {
  if (!prepared?.replacement) return;
  const key = keptSaveKey(name);
  if (applied) { markUpload(key); return; }
  // A cancelled launch, unavailable BIOS or rejected state must not cost
  // the player their old copy. Never roll back a subsequent writer.
  await dbSnapshot([key], (data, store) => {
    if (keptVersion(data.get(key)) !== keptVersion(prepared.replacement)) return;
    if (prepared.prev == null) store.delete(key);
    else store.put(prepared.prev, key);
  });
};

// The ROM stays out of the archive. Its digest lets a fresh library match
// a renamed game without trusting the name in a downloaded file.
const SAVE_MANIFEST = "dingbat-saves.json";
const PREVIEW_MAX = 2 * 1024 * 1024;
const PREVIEW_TYPES = new Set(["image/png", "image/jpeg", "image/webp", "image/gif"]);
const recoveryZip = async (name, { files, rom }) => {
  const digest = rom && await romSha256(rom);
  if (!digest) throw new Error("Cannot identify the ROM");
  const manifest = { version: 2, rom: digest, system: systemOf(name), game: name,
    created: Date.now(), files: [] };
  const previews = [];
  for (const { data, pic, thumb, ...entry } of files) {
    const image = thumb ? exportDataUrl(thumb) : null;
    const bytes = image?.bytes || await exportBlobBytes(pic);
    const type = image ? thumb.slice(5, thumb.indexOf(";")) : pic?.type;
    if (bytes?.length && bytes.length <= PREVIEW_MAX && PREVIEW_TYPES.has(type)) {
      const path = "Previews/" + previews.length + (image?.ext || exportImgExt(pic));
      previews.push({ name: path, data: bytes });
      entry.preview = { path, type };
    }
    manifest.files.push(entry);
  }
  const data = new TextEncoder().encode(JSON.stringify(manifest));
  if (data.length > 65536 || [...files, ...previews].reduce((n, f) => n + f.data.length, data.length) > ZIP_ENTRY_MAX)
    throw new Error("Backup too large");
  recoveryPuts(name, files); // do not offer an archive the importer would reject
  return ZipWrite.blob([
    { name: SAVE_MANIFEST, data },
    ...files.map((f) => ({ name: f.path, data: f.data })),
    ...previews,
  ]);
};

// Only the stored ZIP format we write. Check every entry before adding
// anything, including the manifest. Paths never become database keys.
const readRecoveryZip = async (zip) => {
  const fail = () => { throw new Error("Invalid Save Center backup"); };
  const limit = 3 + NUM_STATE_SLOTS + 1 + CKPT_SLOTS;
  if (zip.entries.length < 2 || zip.entries.length > 2 * limit + 1) fail();
  const entries = new Map();
  let total = 0;
  for (const e of zip.entries) {
    total += e.uncompSize;
    if (entries.has(e.name) || e.method !== 0 || !e.uncompSize ||
        e.compSize !== e.uncompSize || total > ZIP_ENTRY_MAX ||
        (e.name === SAVE_MANIFEST && e.uncompSize > 65536)) fail();
    entries.set(e.name, e);
  }
  const take = async (path) => {
    const e = entries.get(path);
    if (!e) fail();
    entries.delete(path);
    const data = await zip.extract(e);
    if (data.length !== e.uncompSize || ZipWrite.crc32(data) !== e.crc) fail();
    return data;
  };
  const manifest = JSON.parse(new TextDecoder().decode(await take(SAVE_MANIFEST)));
  if (![1, 2].includes(manifest.version) || !/^[a-f0-9]{64}$/.test(manifest.rom) ||
      !["GB", "GBC", "GBA", "DS"].includes(manifest.system) ||
      !Array.isArray(manifest.files) || !manifest.files.length || manifest.files.length > limit) fail();
  const files = [];
  for (const { preview, pic, thumb, ...item } of manifest.files) {
    // Only accept pictures from bounded, checksummed image entries.
    const f = { ...item, data: await take(item.path) };
    if (preview) {
      if (manifest.version !== 2 || !["slot", "session", "checkpoint"].includes(f.kind) ||
          !PREVIEW_TYPES.has(preview.type) || entries.get(preview.path)?.uncompSize > PREVIEW_MAX) fail();
      const image = await take(preview.path);
      if (f.kind === "slot") f.thumb = "data:" + preview.type + ";base64," + bytesToB64(image);
      else f.pic = new Blob([image], { type: preview.type });
    }
    files.push(f);
  }
  if (entries.size) fail();
  const game = typeof manifest.game === "string" ? manifest.game.slice(0, 200) : "";
  const created = Number.isSafeInteger(manifest.created) && manifest.created > 0 &&
    manifest.created <= 8640000000000000 ? manifest.created : null;
  return { rom: manifest.rom, system: manifest.system, game, created, files };
};

const recoveryPuts = (name, files) => {
  const puts = new Map();
  const list = [];
  const fail = () => { throw new Error("Invalid recovery record"); };
  const put = (key, value) => {
    if (puts.has(key)) fail();
    puts.set(key, value);
  };
  const number = (v = 0) => {
    if (!Number.isFinite(v) || v < 0 || v > Number.MAX_SAFE_INTEGER) fail();
    return v;
  };
  const slot = (i, count) => {
    if (!Number.isInteger(i) || i < 0 || i >= count) fail();
    return i;
  };
  const checkpoint = (i, bytes, meta, pic) => {
    const s = slot(i, CKPT_SLOTS);
    list.push({ slot: s, ...meta });
    put(ckptKey(name, s), { bytes, ...meta, pic });
  };
  for (const f of files) {
    const bytes = f.data;
    switch (f.kind) {
      case "battery": put(linkSaveKey(name, slot(f.player, 2)), bytes); break;
      case "previous":
        if (!["deleted", "replaced"].includes(f.why)) fail();
        put(keptSaveKey(name), { data: bytes, why: f.why, at: number(f.at),
          del: number(f.del), kept: number(f.kept) });
        break;
      case "slot": {
        const i = slot(f.slot, NUM_STATE_SLOTS);
        put(slotStateKey(name, i), bytes);
        if (f.ts || f.thumb) put(slotMetaKey(name, i), cleanStateMeta({ ts: number(f.ts), thumb: f.thumb }));
        break;
      }
      case "session":
      case "checkpoint": {
        if (f.saveSig != null && (typeof f.saveSig !== "string" || !/^\d+:\d+$/.test(f.saveSig))) fail();
        const meta = { ts: number(f.ts), play: number(f.play), saveSig: f.saveSig };
        if (f.kind === "checkpoint") checkpoint(f.slot, bytes, meta, f.pic);
        else {
          put(autoStateKey(name), { bytes, ...meta });
          if (f.pic) put(sessionPicKey(name), { ts: meta.ts, blob: f.pic });
          if (f.sharedSlot != null) checkpoint(f.sharedSlot, bytes, meta, f.pic);
        }
        break;
      }
      default: fail();
    }
  }
  if (list.length) put(ckptIndexKey(name), { list, play: Math.max(...list.map(e => e.play)) });
  return puts;
};

// Serialise the import with both halves of sync. The durable marker also
// protects an offline restore from a later first pull or Sync now.
const restoreProgress = (name, rom, puts) => runExclusive(async () => {
  const busy = () => isRomLoaded(name) || loadingName === name || syncDownloading.has(name);
  if (busy()) return false;
  const records = new Map(puts);
  records.set(restoreKey(name), true);
  const old = records.get(keptSaveKey(name));
  if (old) {
    // Preserve the original save date, start a new 30-day retention window.
    const now = Date.now();
    records.set(keptSaveKey(name), { ...old, del: now, kept: now });
  }
  const { saves, session, checkpoints, kept } = perGameKeys(name);
  const commit = () => dbRestoreProgress(romKey(name), rec => {
    const bytes = exportBytes(rec?.data);
    return bytes && sameRomBytes(bytes, rom) && !busy();
  }, [...saves, ...session, ...checkpoints, ...kept], records);
  let restored;
  try {
    restored = await commit();
  } catch (err) {
    // Private WebKit can reject Blob records. Retry the whole transaction
    // without these optional pictures, retaining the same conflict guards.
    if (!["DataCloneError", "UnknownError"].includes(err?.name) ||
        ![...records.values()].some(v => v?.pic instanceof Blob || v?.blob instanceof Blob)) throw err;
    records.delete(sessionPicKey(name));
    for (const [key, rec] of records) if (rec?.pic instanceof Blob) records.set(key, { ...rec, pic: null });
    restored = await commit();
  }
  if (restored) markGameUpload(name);
  return restored;
});
