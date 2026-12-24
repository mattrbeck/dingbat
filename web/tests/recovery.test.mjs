import test from 'node:test';
import assert from 'node:assert/strict';
import { webcrypto } from 'node:crypto';
import { loadApp, u8, settle } from "./helpers.mjs";
import { makeDrive } from "./drivefake.mjs";
const name = 'Test.gb';
const rom = u8(1, 2, 3, 4);
const romKey = 'rom:' + name, save = 'save:' + name;
const quick = 'state:' + name, kept = 'oldsave:' + name;
const device = async () => {
  const app = await loadApp();
  app.sandbox.crypto = webcrypto;
  app.idb.set(romKey, { name, data: rom });
  app.idb.set('recent', [{ name, ts: Date.now() }]);
  return app;
};

async function archive(records) {
  const source = await device();
  for (const [key, value] of records) source.idb.set(key, value);
  const items = (await source.runIn('exportInventory')(name)).filter(i => i.kind !== 'rom');
  // A battery alone goes out as a bare .sav; a second file makes it a zip.
  const extra = { kind: 'cheats', files: [{ path: 'Test.cht', data: u8(1) }] };
  const { blob } = source.runIn('exportPackage')(name, [...items, extra], Date.now(), await source.runIn('romIdentity')(rom));
  const zip = await source.runIn('unzip')(await blob.arrayBuffer());
  return source.runIn('readProgress')(zip, await source.runIn('exportInfo')(zip));
}
const restore = (app, backup) => app.runIn('restoreProgress')(name, rom, backup.files);

test('restore into a device that has not pulled yet preserves existing Drive progress', async () => {
  const backup = await archive([[save, u8(10)], [quick, u8(20)]]);
  const app = await device();
  const drive = makeDrive({ seed: {
    library: { recents: app.idb.get('recent'), tomb: [], ren: [] },
    [save]: u8(99), [quick]: u8(88), [romKey]: rom,
  }});
  app.setFetch(drive.fetch);
  app.api.syncState = { queueUp: [], queueDel: [], queueRen: [], tomb: [], ren: [],
    sigs: {}, rmt: {}, delTs: {}, acct: 'a1', parked: {}, connected: true };
  app.api.gdriveToken = 'test';
  app.api.gdriveTokenExp = Date.now() + 3600e3;
  await restore(app, backup);
  await settle();
  await app.api.flushSync();
  await settle();
  assert.deepEqual([drive.get(save)?.bytes[0], drive.get(quick)?.bytes[0]], [99, 88]);
});

test('a kept save from an older archive survives the first startup cleanup', async () => {
  const then = Date.now() - 31 * 86400e3;
  const backup = await archive([[kept, {
    data: u8(7), at: then, del: then, kept: then, why: 'replaced',
  }]]);
  const app = await device();
  assert.equal(await restore(app, backup), true);
  await app.runIn('expireKeptSaves()');
  assert.equal(app.idb.get(kept)?.data[0], 7);
});

test('a save changed while the picker was open requires renewed consent before replacing the kept copy', async () => {
  const app = await device();
  app.runIn(`globalThis.Module = {
    ccall: () => {}, _wasm_load_state: () => 1, _wasm_flush_save: () => {},
    _malloc: () => 8, _free: () => {}, memory: { buffer: new ArrayBuffer(256) }
  }`);
  const original = u8(10);
  app.idb.set(save, original);
  app.idb.set(kept, { data: u8(7), at: 1, del: 1, kept: 1, why: 'replaced' });
  app.idb.set('stateauto:' + name, { bytes: u8(4), ts: 3000, play: 5000,
    saveSig: app.runIn('saveSignature')(original) });
  await app.runIn('openMomentsModal')(name);
  assert.equal(app.document.getElementById('moments-note').textContent, '');
  const selected = app.runIn('momentsList[0]');
  app.idb.set(save, u8(99)); // a second device or tab
  const launched = await app.runIn('resumeMoment')(name, selected);
  await settle();
  assert.deepEqual([launched, app.idb.get(kept)?.data[0]], [false, 7]);
});

test('an offline restore survives restart and first pull even with an orphaned remote slot', async () => {
  const backup = await archive([[save, u8(10)], [quick, u8(20)]]);
  const first = await device();
  assert.equal(await restore(first, backup), true);
  const app = await device();
  for (const [key, value] of first.idb) app.idb.set(key, value);
  const drive = makeDrive({ seed: {
    library: { recents: app.idb.get('recent'), tomb: [], ren: [] },
    [save]: u8(99), [romKey]: rom, 'state:Test (2).gb': u8(77),
  }});
  app.setFetch(drive.fetch);
  app.api.syncState.connected = true;
  app.api.gdriveToken = 'test';
  app.api.gdriveTokenExp = Date.now() + 3600e3;
  await app.api.pullSync();
  await settle();
  await app.runIn('runFullSync()');
  await settle();
  assert.equal(drive.get(save).bytes[0], 99);
  assert.equal(drive.get('state:Test (2).gb').bytes[0], 77);
  assert.equal(app.idb.get('save:Test (3).gb')[0], 10);
  assert.equal(drive.get('state:Test (3).gb').bytes[0], 20);
  assert.equal(app.idb.has('restore:Test (3).gb'), false);
});

test('a retained copy changed in another tab blocks recovery, even with an unchanged battery', async () => {
  const app = await device();
  app.idb.set(save, u8(1));
  app.idb.set('stateauto:' + name, { bytes: u8(2), ts: 100, saveSig: null });
  const choice = (await app.runIn('recoveryInventory')(name)).moments[0];
  app.idb.set(kept, { data: u8(22), kept: 4 });
  assert.equal(await app.runIn('prepareMoment')(name, choice), null);
  assert.equal(app.idb.get(kept).data[0], 22);
});

test('a state the core rejects leaves the prior recovery copy intact', async () => {
  const app = await device();
  app.runIn(`globalThis.Module = {
    ccall: () => {}, _wasm_load_state: () => 0, _wasm_flush_save: () => {},
    _malloc: () => 8, _free: () => {}, memory: { buffer: new ArrayBuffer(256) }
  }`);
  app.idb.set(save, u8(1));
  app.idb.set(kept, { data: u8(22), kept: 4 });
  app.idb.set('stateauto:' + name, { bytes: u8(2), ts: 100, saveSig: null });
  const choice = (await app.runIn('recoveryInventory')(name)).moments[0];
  assert.equal(await app.runIn('resumeMoment')(name, choice), false);
  assert.equal(app.idb.get(kept).data[0], 22);
});

test('a first pull in flight finishes before restore can write over another device', async () => {
  const app = await device();
  const backup = await archive([[save, u8(10)]]);
  const drive = makeDrive({ seed: {
    library: { recents: app.idb.get('recent'), tomb: [], ren: [] }, [romKey]: rom,
  }});
  app.setFetch(drive.fetch);
  app.api.syncState.connected = true;
  app.api.gdriveToken = 'test';
  app.api.gdriveTokenExp = Date.now() + 3600e3;
  const gate = drive.hold(e => e.url.includes('spaces=appDataFolder'));
  const pull = app.api.pullSync();
  await gate.reached;
  const result = restore(app, backup);
  drive.add(save, u8(99));
  gate.release();
  await pull;
  assert.equal(await result, false);
  assert.equal(app.idb.get(save)[0], 99);
  assert.equal(app.idb.has('restore:' + name), false);
});

test('restored copies retain their original date and expire 30 days after import', async () => {
  const app = await device();
  const day = 86400e3, at = Date.now() - 80 * day, now = Date.now();
  const backup = await archive([[kept, { data: u8(7), at, del: at, kept: at, why: 'deleted' }]]);
  app.runIn('Date.now = () => ' + now);
  await restore(app, backup);
  assert.equal(app.idb.get(kept).at, at);
  for (const age of [29, 30, 31]) {
    app.runIn('Date.now = () => ' + (now + age * day));
    await app.runIn('expireKeptSaves()');
    assert.equal(app.idb.has(kept), age < 30);
  }
});

test('a pending Drive download blocks a restore under its name', async () => {
  const app = await device();
  app.runIn('syncDownloading').add(name);
  assert.equal(await restore(app, await archive([[save, u8(1)]])), false);
  assert.equal(app.idb.has(save), false);
});

test('a newer remote game generation cannot clear an offline restore during the first pull', async () => {
  const app = await device();
  await restore(app, await archive([[quick, u8(44)]]));
  const drive = makeDrive({ seed: {
    library: { recents: [{ name, ts: Date.now(), gen: 2 }], tomb: [], ren: [] }, [romKey]: rom,
  }});
  app.setFetch(drive.fetch);
  app.api.syncState.connected = true;
  app.api.gdriveToken = 'test';
  app.api.gdriveTokenExp = Date.now() + 3600e3;
  await app.api.pullSync();
  assert.equal(app.idb.get('state:Test (2).gb')?.[0], 44);
});

test('a restored game that cannot move aside holds back only itself', async () => {
  const app = await device();
  await restore(app, await archive([[save, u8(10)]]));
  app.idb.set('rom:Other.gb', { name: 'Other.gb', data: u8(5, 6) });
  app.idb.set('save:Other.gb', u8(7));
  app.idb.set('recent', [{ name, ts: 2 }, { name: 'Other.gb', ts: 1 }]);
  const drive = makeDrive({ seed: {
    library: { recents: app.idb.get('recent'), tomb: [], ren: [] }, [romKey]: rom, [save]: u8(99),
  }});
  app.setFetch(drive.fetch);
  Object.assign(app.api.syncState, { connected: true, queueUp: ['save:Other.gb', save] });
  app.api.gdriveToken = 'test';
  app.api.gdriveTokenExp = Date.now() + 3600e3;
  app.runIn('loadingName = ' + JSON.stringify(name)); // mid-load: it cannot be renamed
  await app.api.flushSync();
  await app.api.flushSync();
  await settle();
  assert.equal(drive.get('save:Other.gb')?.bytes[0], 7);
  assert.equal(drive.get(save).bytes[0], 99);
  assert.equal(app.idb.get(save)[0], 10);
  assert.equal(app.toasts.filter(t => /syncs once it’s closed/.test(t)).length, 1, 'said once');

  app.runIn('loadingName = null');
  await app.api.flushSync();
  await settle();
  assert.equal(drive.get(save).bytes[0], 99);
  assert.equal(drive.get('save:Test (2).gb')?.bytes[0], 10);
});

test('uploads that fail half-way leave the restored game under its name', async () => {
  const backup = await archive([[save, u8(10)], [quick, u8(20)]]);
  const app = await device();
  const drive = makeDrive({ seed: { library: { recents: [], tomb: [], ren: [] } } });
  let failing = true;
  app.setFetch(async (url, opts) => {
    const went = opts?.body && new TextDecoder().decode(new Uint8Array(await new Blob([opts.body]).arrayBuffer()));
    if (failing && went?.includes(quick)) return new Response('', { status: 500 });
    return drive.fetch(url, opts);
  });
  app.api.syncState.connected = true;
  app.api.gdriveToken = 'test';
  app.api.gdriveTokenExp = Date.now() + 3600e3;
  assert.equal(await restore(app, backup), true);
  await settle();
  await app.api.flushSync();
  await settle();
  assert.equal(drive.get(save).bytes[0], 10, 'the save went up');
  assert.ok(!drive.get(quick), 'and the state did not');
  assert.equal(app.idb.has('restore:' + name), true);
  failing = false;
  await app.api.flushSync();
  await settle();
  assert.equal(app.idb.has(romKey), true, 'its own save on Drive is not another copy of the game');
  assert.equal(drive.get(quick)?.bytes[0], 20);
  assert.equal(app.idb.has('restore:' + name), false);
});

const signedIn = (app, drive) => {
  app.setFetch(drive.fetch);
  Object.assign(app.api.syncState, { connected: true, acct: 'a1' });
  app.api.gdriveToken = 'test';
  app.api.gdriveTokenExp = Date.now() + 3600e3;
};
const theAccounts = (recents) => makeDrive({ seed: {
  library: { recents, tomb: [], ren: [] }, [romKey]: rom, [save]: u8(99),
}});

for (const restored of [true, false]) {
  test((restored ? 'a restored game' : 'a game') + ' renamed before its first sync leaves the account\'s own under the old name', async () => {
    const app = await device();
    const drive = theAccounts([{ name, ts: 1 }]);
    signedIn(app, drive);
    if (restored) assert.equal(await restore(app, await archive([[save, u8(10)]])), true);
    else app.idb.set(save, u8(10));
    await settle();
    assert.equal((await app.runIn('renameGame')(name, 'Mine.gb')).ok, true);
    await app.runIn('runFullSync()');
    await settle();
    assert.equal(drive.get(save)?.bytes[0], 99);
    assert.equal(drive.get('save:Mine.gb')?.bytes[0], 10);
    assert.equal(app.idb.get('save:Mine.gb')?.[0], 10);
  });
}

test('a reset of a restored game that cannot move aside yet spares the account\'s save', async () => {
  const app = await device();
  const drive = theAccounts([{ name, ts: 1 }]);
  signedIn(app, drive);
  await restore(app, await archive([[save, u8(10)]]));
  await app.runIn('resetGameSaves')(name);
  app.runIn('loadingName = ' + JSON.stringify(name));
  await app.api.flushSync();
  await settle();
  assert.equal(drive.get(save)?.bytes[0], 99);
  app.runIn('loadingName = null');
  await app.runIn('runFullSync()');
  await settle();
  assert.equal(drive.get(save)?.bytes[0], 99);
});

for (const synced of [true, false]) {
  test('a game deleted, added again and restored keeps its name' + (synced ? '' : ', with the delete still to reach Drive'), async () => {
    const app = await device();
    app.idb.set(save, u8(5));
    const drive = makeDrive({ seed: { library: { recents: [], tomb: [], ren: [] } } });
    signedIn(app, drive);
    app.runIn('markGameUpload')(name);
    await settle();
    await app.api.flushSync();
    await settle();
    assert.equal(drive.get(save)?.bytes[0], 5);
    await new Promise((r) => setTimeout(r, 5));
    await app.runIn('deleteGameEverywhere')(name);
    if (synced) await app.api.flushSync();
    await settle();
    await new Promise((r) => setTimeout(r, 5));
    await app.runIn('addRecentRom')(name, rom, null);
    assert.equal(await restore(app, await archive([[save, u8(10)]])), true);
    await settle();
    await app.runIn('runFullSync()');
    await settle();
    assert.equal(drive.get(save)?.bytes[0], 10);
    assert.equal(app.idb.get(save)?.[0], 10);
    assert.equal(app.idb.has('rom:Test (2).gb'), false);
    assert.deepEqual(app.toasts.filter((t) => /already has/.test(t)), []);
  });
}

test('a game renamed while its first upload is on the wire goes up once, under the new name', async () => {
  const app = await device();
  const drive = makeDrive({ seed: { library: { recents: [], tomb: [], ren: [] } } });
  signedIn(app, drive);
  app.runIn('markGameUpload')(name);
  await settle();
  const gate = drive.hold((e) => e.url.includes('/upload/drive/v3/files'));
  const flush = app.api.flushSync();
  await gate.reached;
  assert.equal((await app.runIn('renameGame')(name, 'Mine.gb')).ok, true);
  gate.release();
  await flush;
  await app.runIn('runFullSync()');
  await app.runIn('runFullSync()');
  await settle();
  assert.deepEqual(drive.names(), ['rom:Mine.gb']);
  assert.equal(app.idb.get('recent').map((r) => r.name).join(), 'Mine.gb');
});

const ten = async (app) => assert.equal(await restore(app, await archive([[save, u8(10)]])), true);
const sync = async (app) => { await app.runIn('runFullSync()'); await settle(); };
const bare = async () => {
  const app = await device();
  app.idb.delete(romKey);
  app.idb.set('recent', []);
  return app;
};
const addRom = async (app, n = name, bytes = rom) => { await app.runIn('addRecentRom')(n, bytes, null); await settle(); };
const tick = () => new Promise((r) => setTimeout(r, 5));

test('a game added after a pull, restored and renamed leaves the account\'s own', async () => {
  const app = await bare();
  const drive = theAccounts([{ name, ts: 1 }]);
  signedIn(app, drive);
  await app.api.pullSync();
  await settle();
  app.idb.delete(save); // the pull's copy never came down, or was removed here
  await addRom(app);
  await ten(app);
  assert.equal((await app.runIn('renameGame')(name, 'Mine.gb')).ok, true);
  await sync(app);
  assert.equal(drive.get(save)?.bytes[0], 99);
  assert.equal(drive.get('save:Mine.gb')?.bytes[0], 10);
});

test('another ROM of the same name, held through a pull and then renamed, leaves the account\'s own', async () => {
  const app = await device();
  app.idb.set(romKey, { name, data: u8(9, 9) });
  app.idb.set(save, u8(10));
  const drive = theAccounts([{ name, ts: 1 }]);
  signedIn(app, drive);
  app.runIn('loadingName = ' + JSON.stringify(name));
  await app.api.pullSync();
  await settle();
  app.runIn('loadingName = null');
  assert.equal((await app.runIn('renameGame')(name, 'Mine.gb')).ok, true);
  await sync(app);
  assert.deepEqual([drive.get(save)?.bytes[0], drive.get(romKey)?.bytes[0]], [99, 1]);
  assert.deepEqual([drive.get('save:Mine.gb')?.bytes[0], drive.get('rom:Mine.gb')?.bytes[0]], [10, 9]);
});

test('a restore after the ROM alone has synced leaves the account\'s save', async () => {
  const app = await bare();
  const drive = theAccounts([{ name, ts: 1 }]);
  signedIn(app, drive);
  await addRom(app);
  await app.api.flushSync();
  await settle();
  assert.ok(app.api.syncState.sigs[romKey]);
  await ten(app);
  await settle();
  await app.api.flushSync();
  await settle();
  assert.equal(drive.get(save)?.bytes[0], 99);
  assert.equal(drive.get('save:Test (2).gb')?.bytes[0], 10);
});

test('a restore under a name one of the account\'s games is being renamed to leaves that game\'s save', async () => {
  const app = await bare();
  const drive = theAccounts([{ name, ts: 1 }]);
  signedIn(app, drive);
  app.idb.set('recent', [{ name, ts: 1 }]);
  assert.equal((await app.runIn('renameGame')(name, 'Mine.gb')).ok, true);
  await addRom(app, 'Mine.gb');
  assert.equal(await app.runIn('restoreProgress')('Mine.gb', rom, (await archive([[save, u8(10)]])).files), true);
  await sync(app);
  assert.equal(drive.get('save:Mine.gb')?.bytes[0], 99);
  assert.equal(drive.get('save:Mine (2).gb')?.bytes[0], 10);
});

for (const restored of [true, false]) {
  test((restored ? 'a restored game' : 'another ROM of the same name') + ' does not move onto a name that was deleted', async () => {
    const app = await bare();
    const drive = theAccounts([{ name, ts: 1 }]);
    signedIn(app, drive);
    await addRom(app, 'Test (2).gb');
    if (!restored) await sync(app);
    await tick();
    await app.runIn('deleteGameEverywhere')('Test (2).gb');
    if (!restored) await app.api.flushSync();
    await tick();
    app.idb.delete(save);
    delete app.api.syncState.sigs[romKey];
    await addRom(app, name, restored ? rom : u8(9, 9));
    if (restored) await ten(app);
    else { app.idb.set(save, u8(10)); app.runIn('markUpload')(save); }
    await app.api.flushSync();
    await settle();
    await sync(app);
    assert.equal(drive.get(save)?.bytes[0], 99);
    assert.equal(drive.get('save:Test (3).gb')?.bytes[0], 10);
    assert.equal(app.idb.get('save:Test (3).gb')?.[0], 10);
  });
}

test('a restored game moved aside cannot be renamed back over the account\'s', async () => {
  const app = await device();
  const drive = theAccounts([{ name, ts: 1 }]);
  signedIn(app, drive);
  await ten(app);
  await app.api.flushSync();
  await settle();
  assert.equal(app.idb.get('save:Test (2).gb')?.[0], 10);
  assert.equal((await app.runIn('renameGame')('Test (2).gb', name)).ok, false);
  await sync(app);
  assert.equal(drive.get(save)?.bytes[0], 99);
  assert.equal(drive.get('save:Test (2).gb')?.bytes[0], 10);
});

test('a restore after the ROM alone has synced, renamed before it syncs, leaves the account\'s save', async () => {
  const app = await bare();
  const drive = theAccounts([{ name, ts: 1 }]);
  signedIn(app, drive);
  await addRom(app);
  await app.api.flushSync();
  await settle();
  await ten(app);
  assert.equal((await app.runIn('renameGame')(name, 'Mine.gb')).ok, true);
  await app.api.flushSync();
  await settle();
  await sync(app);
  assert.equal(drive.get(save)?.bytes[0], 99);
  assert.equal(drive.get('save:Mine.gb')?.bytes[0], 10);
});

for (const playing of [false, true]) {
  test('the file of a game only on Drive, added and saved in, does not replace its save' + (playing ? ' while it is played' : ''), async () => {
    const app = await bare();
    const drive = theAccounts([{ name, ts: 1 }]);
    signedIn(app, drive);
    await app.api.pullSync();
    await settle();
    await addRom(app);
    await app.api.flushSync();
    await settle();
    app.sandbox.FS.files.set('rom.sav', u8(10));
    app.api.currentOriginalName = name;
    app.api.currentRomName = 'rom.gb';
    await app.runIn('persistSave(currentRomName, currentOriginalName)');
    if (!playing) app.api.currentOriginalName = app.api.currentRomName = null;
    await app.api.flushSync();
    for (let i = 0; i < 10; i++) await settle();
    assert.equal(drive.get(save)?.bytes[0], 99);
    if (playing) assert.equal(app.idb.get(save)?.[0], 10, 'the game being played keeps its save until asked');
    else {
      assert.equal(app.idb.get(save)?.[0], 99);
      assert.equal(app.idb.get(kept)?.data[0], 10, 'this one is kept to restore');
    }
  });
}

test('a save held back is not a sync under way', async () => {
  const app = await bare();
  const drive = theAccounts([{ name, ts: 1 }]);
  signedIn(app, drive);
  await addRom(app);
  app.sandbox.FS.files.set('rom.sav', u8(10));
  app.api.currentOriginalName = name;
  app.api.currentRomName = 'rom.gb';
  await app.runIn('persistSave(currentRomName, currentOriginalName)');
  await sync(app);
  for (let i = 0; i < 10; i++) await settle();
  assert.ok(app.api.syncState.queueUp.includes(save));
  assert.notEqual(app.runIn('syncStatus'), 'syncing');
  assert.equal(app.runIn('heroSyncWord')(name), 'Not synced yet');
});

test('a restored game renamed away leaves nothing that passes for this device\'s copy of the name', async () => {
  const app = await bare();
  const drive = theAccounts([{ name, ts: 1 }]);
  signedIn(app, drive);
  await addRom(app);
  await app.api.flushSync();
  await settle();
  await ten(app);
  assert.equal((await app.runIn('renameGame')(name, 'Mine.gb')).ok, true);
  await addRom(app, name, u8(9, 9));
  app.idb.set(save, u8(12));
  app.runIn('markUpload')(save);
  await sync(app);
  await sync(app);
  assert.deepEqual([drive.get(save)?.bytes[0], drive.get(romKey)?.bytes[0]], [99, 1]);
  assert.equal(drive.get('save:Test (2).gb')?.bytes[0], 12);
});
