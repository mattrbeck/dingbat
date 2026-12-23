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
  const inv = await source.runIn('recoveryInventory')(name, true);
  const blob = await source.runIn('recoveryZip')(name, inv);
  const zip = await source.runIn('unzip')(await blob.arrayBuffer());
  return source.runIn('readRecoveryZip')(zip);
}
const restore = (app, backup) => app.runIn('restoreProgress')(
  name, rom, app.runIn('recoveryPuts')(name, backup.files));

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
  assert.equal(app.document.getElementById('moments-note').hidden, true);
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
