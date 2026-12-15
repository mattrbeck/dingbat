// Tests for the signaling server's room lifecycle — in particular that a
// connection code is FREED the instant its clients go away. This is the
// contract the same-browser BroadcastChannel fast path relies on: when two tabs
// of one browser pair locally, each closes its signaling socket, and the server
// must release the code immediately (not hold it until the 10-minute TTL) so it
// can be reused right away.
//
// Zero dependencies, mirroring server.js: a tiny masked-frame WebSocket client
// is implemented inline so this runs on any Node version without a global
// WebSocket. Spawns its own server on a throwaway port; exits non-zero on any
// failed assertion.

import net from 'node:net';
import http from 'node:http';
import crypto from 'node:crypto';
import { spawn } from 'node:child_process';
import { fileURLToPath } from 'node:url';
import { dirname, join } from 'node:path';
import { tmpdir } from 'node:os';
import { writeFileSync, unlinkSync } from 'node:fs';

const HERE = dirname(fileURLToPath(import.meta.url));
const SERVER = join(HERE, 'server.js');
const PORT = 8791; // distinct from the default 8790 so a dev server can coexist
const PORT2 = 8792; // scratch servers for the abuse-limit scenarios
const PORT_GOOGLE = 8793; // the fake Google token endpoint
const HOST = '127.0.0.1';

// ---------------- minimal WebSocket client ----------------
// Client frames must be masked (RFC 6455); the server replies unmasked.

function wsConnect(port, extraHeaders = '') {
  return new Promise((resolve, reject) => {
    const socket = net.connect(port, HOST, () => {
      const key = crypto.randomBytes(16).toString('base64');
      socket.write(
        'GET / HTTP/1.1\r\n' +
        `Host: ${HOST}:${port}\r\n` +
        'Upgrade: websocket\r\n' +
        'Connection: Upgrade\r\n' +
        `Sec-WebSocket-Key: ${key}\r\n` +
        'Sec-WebSocket-Version: 13\r\n' +
        extraHeaders + '\r\n');
    });
    socket.on('error', reject);

    let handshakeDone = false;
    let buf = Buffer.alloc(0);
    const queue = [];   // received JSON messages not yet awaited
    const waiters = []; // pending next() resolvers

    const client = {
      isClosed: false,
      onclose: null,
      pongs: 0,     // pongs whose payload is one repeated byte (as this suite pings)
      badFrames: 0, // frames no server should send: torn, or of another opcode
      pause() { socket.pause(); },
      resume() { socket.resume(); },
      sendFrame(opcode, payload) {
        const mask = crypto.randomBytes(4);
        const header = payload.length < 126 ? Buffer.from([0x80 | opcode, 0x80 | payload.length])
          : Buffer.from([0x80 | opcode, 0x80 | 126, payload.length >> 8, payload.length & 0xff]);
        const body = Buffer.from(payload);
        for (let i = 0; i < body.length; i++) body[i] ^= mask[i & 3];
        socket.write(Buffer.concat([header, mask, body]));
      },
      send(obj) { client.sendRaw(JSON.stringify(obj)); },
      // Raw text frame (not necessarily JSON) — for the relay-allowlist tests.
      sendRaw(str) {
        const payload = Buffer.from(str, 'utf8');
        const mask = crypto.randomBytes(4);
        const len = payload.length;
        let header;
        if (len < 126) header = Buffer.from([0x81, 0x80 | len]);
        else if (len < 65536) {
          header = Buffer.alloc(4);
          header[0] = 0x81; header[1] = 0x80 | 126; header.writeUInt16BE(len, 2);
        } else {
          header = Buffer.alloc(10);
          header[0] = 0x81; header[1] = 0x80 | 127; header.writeBigUInt64BE(BigInt(len), 2);
        }
        const body = Buffer.from(payload);
        for (let i = 0; i < body.length; i++) body[i] ^= mask[i & 3];
        socket.write(Buffer.concat([header, mask, body]));
      },
      // Resolve with the next server message, or reject after `ms`.
      next(ms = 2000) {
        if (queue.length) return Promise.resolve(queue.shift());
        return new Promise((res, rej) => {
          const t = setTimeout(() => rej(new Error('timeout waiting for a message')), ms);
          waiters.push((m) => { clearTimeout(t); res(m); });
        });
      },
      close() {
        if (client.isClosed) return;
        client.isClosed = true;
        try { socket.write(Buffer.from([0x88, 0x80, 0, 0, 0, 0])); } catch {}
        socket.end();
      },
      // Abrupt: a TCP reset, as a phone dropping off the network can leave.
      reset() { client.isClosed = true; socket.resetAndDestroy(); },
    };

    const markClosed = () => {
      if (!handshakeDone) reject(new Error('closed before handshake'));
      if (client.isClosed) return;
      client.isClosed = true;
      if (client.onclose) client.onclose();
    };
    socket.on('close', markClosed);
    socket.on('end', markClosed);

    socket.on('data', (d) => {
      buf = Buffer.concat([buf, d]);
      if (!handshakeDone) {
        const idx = buf.indexOf('\r\n\r\n');
        if (idx === -1) return;
        const head = buf.subarray(0, idx).toString('utf8');
        if (!/ 101 /.test(head)) { reject(new Error('handshake failed: ' + head)); return; }
        handshakeDone = true;
        buf = buf.subarray(idx + 4);
        resolve(client);
      }
      while (handshakeDone && buf.length >= 2) {
        const opcode = buf[0] & 0x0f;
        let len = buf[1] & 0x7f;
        let off = 2;
        if (len === 126) { if (buf.length < 4) break; len = buf.readUInt16BE(2); off = 4; }
        else if (len === 127) { if (buf.length < 10) break; len = Number(buf.readBigUInt64BE(2)); off = 10; }
        if (buf.length < off + len) break;
        const payload = buf.subarray(off, off + len);
        buf = buf.subarray(off + len);
        if (opcode === 0x8) { socket.end(); markClosed(); break; } // close
        if (opcode === 0x1) {                                     // text
          let m;
          try { m = JSON.parse(payload.toString('utf8')); } catch { client.badFrames++; continue; }
          if (waiters.length) waiters.shift()(m);
          else queue.push(m);
        } else if (opcode === 0xA) {
          if (payload.every((c) => c === payload[0])) client.pongs++; else client.badFrames++;
        } else if (opcode !== 0x9) client.badFrames++;
      }
    });
  });
}

// ---------------- helpers ----------------

const httpGet = (port, path = '/') =>
  new Promise((resolve, reject) => {
    const req = net.connect(port, HOST, () => {
      req.write(`GET ${path} HTTP/1.1\r\nHost: ${HOST}\r\nConnection: close\r\n\r\n`);
    });
    let data = '';
    req.on('data', (d) => (data += d));
    req.on('end', () => resolve(data));
    req.on('error', reject);
  });

// The health page reports "... N live room(s). ..." — read N back.
async function liveRooms(port) {
  const body = await httpGet(port);
  const m = body.match(/(\d+) live room/);
  if (!m) throw new Error('could not read room count from: ' + body);
  return parseInt(m[1], 10);
}

// One HTTP request with arbitrary headers (Origin included); body is JSON.
const httpReq = (port, method, path, body, headers) =>
  new Promise((resolve, reject) => {
    const data = body === null ? '' : JSON.stringify(body);
    const req = http.request({ host: HOST, port, method, path,
      headers: { ...headers, 'Content-Length': Buffer.byteLength(data) } }, (res) => {
      let text = '';
      res.on('data', (d) => (text += d));
      res.on('end', () => {
        let json = null;
        try { json = JSON.parse(text); } catch {}
        resolve({ status: res.statusCode, headers: res.headers, body: text, json });
      });
    });
    req.on('error', reject);
    req.end(data);
  });

const sleep = (ms) => new Promise((r) => setTimeout(r, ms));

// Poll until liveRooms hits `want` (freeing is prompt but not synchronous with
// our socket.end returning) or time out.
async function waitRooms(port, want, ms = 2000) {
  const deadline = Date.now() + ms;
  for (;;) {
    const n = await liveRooms(port);
    if (n === want) return n;
    if (Date.now() > deadline) throw new Error(`rooms stayed at ${n}, wanted ${want}`);
    await sleep(25);
  }
}

let failures = 0;
function assert(cond, msg) {
  if (cond) { console.log(`  ok: ${msg}`); return; }
  failures++;
  console.error(`  FAIL: ${msg}`);
}

// ---------------- scenarios ----------------

async function run() {
  // Default target is the Node server; SIGNAL_CMD lets the same suite exercise
  // an alternative implementation (the Rust server, as CI runs it):
  //   SIGNAL_CMD=rust/target/signaling/dingbat-signaling node server.test.mjs
  const [bin, ...preArgs] = process.env.SIGNAL_CMD
    ? process.env.SIGNAL_CMD.split(' ')
    : [process.execPath, SERVER];

  // Spawn a server on `port` with extra env, wait for it to listen, run `fn`,
  // and always kill it. The room-lifecycle scenarios need SIGNAL_STATS=1 so
  // the health page still reports the live-room count they poll.
  async function withServer(port, env, fn) {
    const srv = spawn(bin, [...preArgs, String(port)],
      { stdio: 'ignore', env: { ...process.env, ...env } });
    srv.on('error', (e) => { console.error('server spawn error', e); process.exit(1); });
    for (let i = 0; ; i++) {
      try { await httpGet(port); break; } catch { if (i > 100) throw new Error('server never came up'); await sleep(50); }
    }
    try { await fn(port); } finally { srv.kill(); await sleep(100); }
  }

  const server = spawn(bin, [...preArgs, String(PORT)],
    { stdio: 'ignore', env: { ...process.env, SIGNAL_STATS: '1' } });
  server.on('error', (e) => { console.error('server spawn error', e); process.exit(1); });

  // Wait for the listener.
  for (let i = 0; ; i++) {
    try { await liveRooms(PORT); break; } catch { if (i > 100) throw new Error('server never came up'); await sleep(50); }
  }

  try {
    // 1) A lone host frees its room the moment it disconnects (and the code is
    //    reusable) — this is a same-browser tab that registered while waiting
    //    for its peer, then paired locally and dropped the signaling socket.
    console.log('waiting-room freed on disconnect:');
    {
      const a = await wsConnect(PORT);
      a.send({ t: 'rendezvous', code: 'FREE1' });
      assert((await a.next()).t === 'waiting', 'first arrival gets "waiting"');
      assert((await waitRooms(PORT, 1)) === 1, 'room is held while waiting');
      a.close();
      assert((await waitRooms(PORT, 0)) === 0, 'room freed immediately on disconnect');
      const b = await wsConnect(PORT);
      b.send({ t: 'rendezvous', code: 'FREE1' });
      assert((await b.next()).t === 'waiting', 'same code is reusable right away');
      b.close();
      await waitRooms(PORT, 0);
    }

    // 2) THE case the request is about: two clients rendezvous (the server
    //    pairs them), then BOTH go away because they linked locally instead —
    //    the code must be freed at once and immediately reusable.
    console.log('paired room freed when both clients go local:');
    {
      const a = await wsConnect(PORT);
      const b = await wsConnect(PORT);
      a.send({ t: 'rendezvous', code: 'LOCAL9' });
      assert((await a.next()).t === 'waiting', 'A waits');
      b.send({ t: 'rendezvous', code: 'LOCAL9' });
      const ap = await a.next(), bp = await b.next();
      assert(ap.t === 'paired' && ap.role === 'host', 'A paired as host');
      assert(bp.t === 'paired' && bp.role === 'guest', 'B paired as guest');
      assert((await waitRooms(PORT, 1)) === 1, 'paired code occupies exactly one room');

      // A third party can't hijack the code while it's in use.
      const c = await wsConnect(PORT);
      c.send({ t: 'rendezvous', code: 'LOCAL9' });
      assert((await c.next()).t === 'error', 'a third client on the same code is rejected');
      c.close();

      // Both peers drop their signaling sockets (they're linked over the
      // BroadcastChannel now) — the room must vanish.
      a.close();
      b.close();
      assert((await waitRooms(PORT, 0)) === 0, 'code freed immediately once both go local');

      const d = await wsConnect(PORT);
      d.send({ t: 'rendezvous', code: 'LOCAL9' });
      assert((await d.next()).t === 'waiting', 'freed code is reusable immediately');
      d.close();
      await waitRooms(PORT, 0);
    }

    // 3) If only ONE paired client drops, the survivor is told and the room is
    //    freed (the server never leaves a half-room dangling).
    console.log('paired room freed + peer notified on one-sided disconnect:');
    {
      const a = await wsConnect(PORT);
      const b = await wsConnect(PORT);
      a.send({ t: 'rendezvous', code: 'HALF7' });
      await a.next(); // waiting
      b.send({ t: 'rendezvous', code: 'HALF7' });
      await a.next(); await b.next(); // paired, paired
      a.close();
      assert((await b.next()).t === 'peer-closed', 'survivor gets "peer-closed"');
      assert((await waitRooms(PORT, 0)) === 0, 'room freed on the one-sided drop');
      b.close();
      await waitRooms(PORT, 0);
    }
  } finally {
    server.kill();
  }

  // One connect + rendezvous + first reply, then hang up.
  async function rzAttempt(port, code, headers = '') {
    const c = await wsConnect(port, headers);
    c.send({ t: 'rendezvous', code });
    const m = await c.next();
    c.close();
    return m;
  }

  // 4) Health page is static by default (no live-room count leaked); the
  //    count only appears under SIGNAL_STATS=1 (what the sections above ran).
  console.log('health page static without SIGNAL_STATS:');
  await withServer(PORT2, {}, async (port) => {
    const body = await httpGet(port);
    assert(/Connect via WebSocket/.test(body), 'health page still answers');
    assert(!/live room/.test(body), 'no room count in the default health page');
  });

  // 5) Per-IP rendezvous rate limit: attempts count before validation, so
  //    short-code failures burn the window too; the 11th in a minute is cut.
  console.log('per-IP rendezvous rate limit:');
  await withServer(PORT2, {}, async (port) => {
    let shortRejects = 0;
    for (let i = 0; i < 10; i++) {
      const m = await rzAttempt(port, 'A'); // too short -> error, but counted
      if (m.t === 'error' && /too short/.test(m.msg)) shortRejects++;
    }
    assert(shortRejects === 10, 'first 10 attempts hit normal validation');
    const m = await rzAttempt(port, 'A');
    assert(m.t === 'error' && /too many attempts/.test(m.msg),
      '11th attempt inside the window is rate-limited');
  });

  // 6) Per-IP concurrent-connection cap (8): the 9th socket from one IP is
  //    turned away; a different client IP (via trusted XFF from localhost)
  //    still gets in.
  console.log('per-IP connection cap:');
  await withServer(PORT2, {}, async (port) => {
    const held = [];
    for (let i = 0; i < 8; i++) held.push(await wsConnect(port));
    const ninth = await wsConnect(port);
    const m = await ninth.next();
    assert(m.t === 'error' && /too many connections/.test(m.msg),
      '9th concurrent socket from one IP is rejected');
    const other = await rzAttempt(port, 'XFF1', 'X-Forwarded-For: 203.0.113.9\r\n');
    assert(other.t === 'waiting', 'another IP (trusted XFF via localhost) still connects');
    for (const c of held) c.close();
    await sleep(250); // let the server observe the closes
    const again = await rzAttempt(port, 'AGAIN');
    assert(again.t === 'waiting', 'closing sockets releases the per-IP count');
  });

  // 7) Per-IP waiting-room cap (4): a 5th unclaimed code from one IP is
  //    refused; pairing one of the rooms frees a slot.
  console.log('per-IP waiting-room cap:');
  await withServer(PORT2, {}, async (port) => {
    const hosts = [];
    for (let i = 1; i <= 4; i++) {
      const c = await wsConnect(port);
      c.send({ t: 'rendezvous', code: `WAIT${i}` });
      assert((await c.next()).t === 'waiting', `waiting room ${i} accepted`);
      hosts.push(c);
    }
    const fifth = await rzAttempt(port, 'WAIT5');
    assert(fifth.t === 'error' && /too many open codes/.test(fifth.msg),
      '5th unclaimed code from one IP is refused');
    const guest = await wsConnect(port);
    guest.send({ t: 'rendezvous', code: 'WAIT1' });
    assert((await guest.next()).t === 'paired', 'pairing one room still works');
    const sixth = await wsConnect(port);
    sixth.send({ t: 'rendezvous', code: 'WAIT6' });
    assert((await sixth.next()).t === 'waiting', 'pairing freed a waiting slot');
    sixth.close();
    guest.close();
    for (const c of hosts) c.close();
  });

  // 8) Origin allowlist: only set-and-mismatched Origins are rejected. A
  //    missing Origin is allowed by design (non-browser clients send none;
  //    the check is CSWSH protection for browsers). Unset allowlist = allow
  //    all, which is what every section above already exercised.
  console.log('origin allowlist:');
  await withServer(PORT2, { SIGNAL_ALLOWED_ORIGINS: 'https://dingbat.example' }, async (port) => {
    let rejected = false;
    try { await wsConnect(port, 'Origin: https://evil.example\r\n'); }
    catch { rejected = true; }
    assert(rejected, 'foreign Origin upgrade is rejected');
    const ok = await rzAttempt(port, 'ORIG1', 'Origin: https://dingbat.example\r\n');
    assert(ok.t === 'waiting', 'allowlisted Origin connects');
    const bare = await rzAttempt(port, 'ORIG2');
    assert(bare.t === 'waiting', 'missing Origin (non-browser client) connects');
  });

  // Pair two fresh sockets on `code`. Each pair gets its own client IP (via
  // trusted XFF from localhost) so many pairs in one section don't trip the
  // per-IP rendezvous rate limit these tests aren't about.
  let pairSeq = 0;
  async function pairUp(port, code) {
    pairSeq++;
    const xff = (n) => `X-Forwarded-For: 198.51.100.${pairSeq * 2 + n}\r\n`;
    const a = await wsConnect(port, xff(0));
    a.send({ t: 'rendezvous', code });
    if ((await a.next()).t !== 'waiting') throw new Error('pairUp: no waiting');
    const b = await wsConnect(port, xff(1));
    b.send({ t: 'rendezvous', code });
    if ((await a.next()).t !== 'paired') throw new Error('pairUp: host not paired');
    if ((await b.next()).t !== 'paired') throw new Error('pairUp: guest not paired');
    return [a, b];
  }

  // 9) Post-pair relay allowlist: the server exists to carry the WebRTC
  //    handshake and NOTHING else. Only {"t":"sdp"} / {"t":"ice"} envelopes
  //    cross; any other type, rendezvous-after-pairing, or a non-JSON blob
  //    closes the room (error to the sender, peer-closed to the peer).
  console.log('post-pair relay allowlist (sdp/ice only):');
  await withServer(PORT2, { SIGNAL_STATS: '1' }, async (port) => {
    // (a) sdp and ice relay fine, both directions, byte-for-byte.
    {
      const [a, b] = await pairUp(port, 'RLY1');
      a.send({ t: 'sdp', d: { type: 'offer', sdp: 'v=0\r\no=- 1 1 IN IP4 0.0.0.0' } });
      const sdp = await b.next();
      assert(sdp.t === 'sdp' && sdp.d.sdp === 'v=0\r\no=- 1 1 IN IP4 0.0.0.0',
        'sdp relays host->guest intact');
      b.send({ t: 'ice', c: { candidate: 'candidate:1 1 udp 2122260223 x', sdpMLineIndex: 0 } });
      const ice = await a.next();
      assert(ice.t === 'ice' && ice.c.candidate === 'candidate:1 1 udp 2122260223 x',
        'ice relays guest->host intact');
      a.close(); b.close();
      await waitRooms(port, 0);
    }
    // (b) a non-signaling type from the host closes the room.
    {
      const [a, b] = await pairUp(port, 'RLY2');
      a.send({ t: 'rbinput', data: 'AAAA' });
      const err = await a.next();
      assert(err.t === 'error' && /only sdp\/ice/.test(err.msg),
        'game-shaped type is rejected with an error');
      assert((await b.next()).t === 'peer-closed', 'peer is told the room is gone');
      await waitRooms(port, 0);
    }
    // ...and from the guest, with an arbitrary unknown type.
    {
      const [a, b] = await pairUp(port, 'RLY3');
      b.send({ t: 'x' });
      const err = await b.next();
      assert(err.t === 'error' && /only sdp\/ice/.test(err.msg),
        'unknown type from the guest is rejected');
      assert((await a.next()).t === 'peer-closed', 'host notified of the closed room');
      await waitRooms(port, 0);
    }
    // rendezvous is pre-pair only; post-pair it is not signaling.
    {
      const [a, b] = await pairUp(port, 'RLY4');
      a.send({ t: 'rendezvous', code: 'OTHER' });
      assert((await a.next()).t === 'error', 'rendezvous after pairing is rejected');
      assert((await b.next()).t === 'peer-closed', 'peer notified');
      await waitRooms(port, 0);
    }
    // a raw non-JSON blob (what a data tunnel would look like) closes the room.
    {
      const [a, b] = await pairUp(port, 'RLY5');
      a.sendRaw('GAMEBYTES not json at all');
      const err = await a.next();
      assert(err.t === 'error' && /not JSON/.test(err.msg), 'raw blob is rejected');
      assert((await b.next()).t === 'peer-closed', 'peer notified');
      await waitRooms(port, 0);
    }
  });

  // 10) Per-room relayed-byte budget: a real handshake is a few KB; a room
  //     that relays 256 KB is a data tunnel and gets shut down even when every
  //     envelope is an allowlisted type.
  console.log('per-room relay byte budget:');
  await withServer(PORT2, { SIGNAL_STATS: '1' }, async (port) => {
    // (c) sustained max-size "sdp" spam trips the budget. Each message is
    // ~60 KB (under the 64 KB per-message cap): 4 fit under 256 KB and relay;
    // the 5th crosses the budget and closes the room.
    {
      const [a, b] = await pairUp(port, 'BDG1');
      const big = 'x'.repeat(60 * 1024);
      let intact = 0;
      for (let i = 0; i < 4; i++) {
        a.send({ t: 'sdp', d: big });
        const m = await b.next();
        if (m.t === 'sdp' && m.d.length === big.length) intact++;
      }
      assert(intact === 4, 'first 4 x 60KB messages stay under budget and relay');
      a.send({ t: 'sdp', d: big });
      const err = await a.next();
      assert(err.t === 'error' && /byte budget/.test(err.msg),
        '5th pushes the room past 256KB and is cut off');
      assert((await b.next()).t === 'peer-closed', 'peer notified of the closed room');
      await waitRooms(port, 0);
    }
    // (d) a realistic WebRTC handshake is nowhere near the budget: a chunky
    // SDP offer + answer and 40 trickled ICE candidates all relay fine.
    {
      const [a, b] = await pairUp(port, 'BDG2');
      const sdpBody = 'v=0\r\no=- 4611731400430051336 2 IN IP4 127.0.0.1\r\n' +
        'a=fingerprint:sha-256 ' + 'AB:'.repeat(31) + 'CD\r\n' +
        'm=application 9 UDP/DTLS/SCTP webrtc-datachannel\r\n'.repeat(20);
      a.send({ t: 'sdp', d: { type: 'offer', sdp: sdpBody } });
      const offer = await b.next();
      assert(offer.t === 'sdp' && offer.d.sdp === sdpBody, 'realistic offer relays');
      b.send({ t: 'sdp', d: { type: 'answer', sdp: sdpBody } });
      assert((await a.next()).t === 'sdp', 'answer relays');
      let iceOk = 0;
      for (let i = 0; i < 40; i++) {
        const cand = {
          t: 'ice',
          c: { candidate: `candidate:${i} 1 udp 2122260223 192.168.1.${i} ${40000 + i} typ srflx raddr 0.0.0.0 rport 9 generation 0 ufrag abcd`, sdpMLineIndex: 0 },
        };
        const [from, to] = i % 2 ? [b, a] : [a, b];
        from.send(cand);
        const m = await to.next();
        if (m.t === 'ice' && m.c.candidate === cand.c.candidate) iceOk++;
      }
      assert(iceOk === 40, '40 trickled ICE candidates relay both ways');
      // The room is still healthy — one more sdp goes through, no error seen.
      a.send({ t: 'sdp', d: { type: 'offer', sdp: 'v=0 renegotiate' } });
      assert((await b.next()).d.sdp === 'v=0 renegotiate',
        'room still open: realistic volume is far under the budget');
      a.close(); b.close();
      await waitRooms(port, 0);
    }
  });

  // ---------------- Drive token broker ----------------
  // A fake Google token endpoint records every form it is sent and answers
  // from `googleReply`.
  const googleForms = [];
  let googleReply = () => [200, {}];
  const google = http.createServer((req, res) => {
    let body = '';
    req.on('data', (d) => (body += d));
    req.on('end', () => {
      const form = Object.fromEntries(new URLSearchParams(body));
      googleForms.push(form);
      const [status, obj] = googleReply(form);
      res.writeHead(status, { 'Content-Type': 'application/json' });
      res.end(JSON.stringify(obj));
    });
  });
  await new Promise((r) => google.listen(PORT_GOOGLE, HOST, r));
  const ORIGIN = 'https://dingbat.gg';
  const brokerEnv = {
    GOOGLE_OAUTH_CLIENT_ID: 'cid.apps.googleusercontent.com',
    GOOGLE_OAUTH_CLIENT_SECRET: 'shh-secret',
    GOOGLE_OAUTH_TOKEN_URL: `http://${HOST}:${PORT_GOOGLE}/token`,
    SIGNAL_ALLOWED_ORIGINS: ORIGIN,
  };

  try {
    await withServer(PORT2, {}, async (port) => {
      const r = await httpReq(port, 'GET', '/oauth', null, { Origin: ORIGIN });
      assert(r.status === 404, 'broker is off without a client secret (404)');
    });

    await withServer(PORT2, brokerEnv, async (port) => {
      let r = await httpReq(port, 'GET', '/oauth', null, { Origin: ORIGIN });
      assert(r.status === 200 && r.json?.oauth === true, 'GET /oauth reports the broker');
      assert(r.headers['access-control-allow-origin'] === ORIGIN, 'CORS echoes an allowed origin');
      assert(r.headers['cache-control'] === 'no-store', 'broker replies are no-store');

      r = await httpReq(port, 'GET', '/oauth', null, { Origin: 'https://evil.example' });
      assert(r.status === 403, 'a foreign origin is refused');

      r = await httpReq(port, 'OPTIONS', '/oauth/refresh', null, {
        Origin: ORIGIN, 'Access-Control-Request-Method': 'POST',
      });
      assert(r.status === 204 && /POST/.test(r.headers['access-control-allow-methods'] || ''),
        'preflight answered');

      r = await httpReq(port, 'GET', '/', null, {});
      assert(/signaling server/.test(r.body), 'health line unchanged');

      // Code exchange: the secret is added server-side, the reply is cut down.
      googleReply = () => [200, {
        access_token: 'at-1', expires_in: 3599, refresh_token: 'rt-1',
        id_token: 'not-forwarded', scope: 'x',
      }];
      googleForms.length = 0;
      r = await httpReq(port, 'POST', '/oauth/exchange', {
        code: 'code-1', code_verifier: 'ver-1', redirect_uri: ORIGIN + '/oauth-callback.html',
      }, { Origin: ORIGIN, 'Content-Type': 'text/plain' });
      assert(r.status === 200, 'exchange succeeds');
      assert(JSON.stringify(r.json) ===
        JSON.stringify({ access_token: 'at-1', expires_in: 3599, refresh_token: 'rt-1' }),
        'exchange returns only access_token, expires_in, refresh_token');
      const f = googleForms[0] || {};
      assert(f.grant_type === 'authorization_code' && f.code === 'code-1' &&
        f.code_verifier === 'ver-1' && f.client_secret === 'shh-secret' &&
        f.client_id === 'cid.apps.googleusercontent.com' &&
        f.redirect_uri === ORIGIN + '/oauth-callback.html',
        'Google receives the code, verifier, redirect and the server-held secret');

      googleForms.length = 0;
      r = await httpReq(port, 'POST', '/oauth/exchange', {
        code: 'code-1', redirect_uri: 'https://evil.example/cb',
      }, { Origin: ORIGIN });
      assert(r.status === 400 && googleForms.length === 0,
        'a redirect outside the allowed origins never reaches Google');

      // Refresh: never hands back a (rotated) refresh token.
      googleReply = () => [200, { access_token: 'at-2', expires_in: 3599, refresh_token: 'rt-x' }];
      googleForms.length = 0;
      r = await httpReq(port, 'POST', '/oauth/refresh', { refresh_token: 'rt-1' }, { Origin: ORIGIN });
      assert(r.status === 200 && r.json.access_token === 'at-2' && !('refresh_token' in r.json),
        'refresh returns a new access token');
      assert(googleForms[0]?.grant_type === 'refresh_token' &&
        googleForms[0]?.refresh_token === 'rt-1', 'Google receives the refresh grant');

      googleReply = () => [400, { error: 'invalid_grant', error_description: 'revoked' }];
      r = await httpReq(port, 'POST', '/oauth/refresh', { refresh_token: 'rt-dead' }, { Origin: ORIGIN });
      assert(r.status === 400 && r.json?.error === 'invalid_grant', 'a dead grant is a 400 invalid_grant');

      r = await httpReq(port, 'POST', '/oauth/refresh', { nope: 1 }, { Origin: ORIGIN });
      assert(r.status === 400, 'a malformed body is a 400');

      r = await httpReq(port, 'POST', '/oauth/refresh', { refresh_token: 'x'.repeat(20000) }, { Origin: ORIGIN });
      assert(r.status === 413, 'an oversized body is refused');

      // Rate limit (the requests above count too).
      googleReply = () => [200, { access_token: 'at-3', expires_in: 3599 }];
      let limited = false;
      for (let i = 0; i < 35 && !limited; i++) {
        r = await httpReq(port, 'POST', '/oauth/refresh', { refresh_token: 'rt-1' }, { Origin: ORIGIN });
        limited = r.status === 429;
      }
      assert(limited, 'per-IP rate limit reached within 35 calls');
    });

    // Google unreachable: 502, which the client treats as "keep the token".
    await withServer(PORT2, { ...brokerEnv, GOOGLE_OAUTH_TOKEN_URL: `http://${HOST}:1/token` },
      async (port) => {
        const r = await httpReq(port, 'POST', '/oauth/refresh', { refresh_token: 'rt-1' }, { Origin: ORIGIN });
        assert(r.status === 502 && r.json?.error === 'upstream', 'Google unreachable is a 502');
      });

    // The secret can come from a file (kept out of the process environment).
    const secretFile = join(tmpdir(), `dingbat-oauth-secret-${process.pid}`);
    writeFileSync(secretFile, 'file-secret\n');
    try {
      const env = { ...brokerEnv, GOOGLE_OAUTH_CLIENT_SECRET: '',
                    GOOGLE_OAUTH_CLIENT_SECRET_FILE: secretFile };
      await withServer(PORT2, env, async (port) => {
        googleReply = () => [200, { access_token: 'at-f', expires_in: 3599 }];
        googleForms.length = 0;
        const r = await httpReq(port, 'POST', '/oauth/refresh', { refresh_token: 'rt-1' }, { Origin: ORIGIN });
        assert(r.status === 200 && googleForms[0]?.client_secret === 'file-secret',
          'GOOGLE_OAUTH_CLIENT_SECRET_FILE supplies the secret');
      });
    } finally { unlinkSync(secretFile); }
  } finally { google.close(); }

  // SIGNAL_MIN_CLIENT turns away clients below that protocol level with an
  // error every build shows (code "update" for the ones that know it); a
  // client at or above it rendezvouses as ever.
  console.log('SIGNAL_MIN_CLIENT turns away older clients:');
  await withServer(PORT2, { SIGNAL_STATS: '1', SIGNAL_MIN_CLIENT: '2' }, async (port) => {
    for (const v of [undefined, 1, '2']) {
      const old = await wsConnect(port);
      old.send({ t: 'rendezvous', code: 'MINV1', ...(v === undefined ? {} : { v }) });
      const e = await old.next();
      assert(e.t === 'error' && e.code === 'update' && /Update dingbat/.test(e.msg),
        `v=${JSON.stringify(v)} is told to update`);
      await sleep(50);
      assert(old.isClosed, 'and its socket closes');
    }
    assert((await liveRooms(port)) === 0, 'a turned-away client holds no room');
    const a = await wsConnect(port), b = await wsConnect(port);
    a.send({ t: 'rendezvous', code: 'MINV2', v: 2 });
    assert((await a.next()).t === 'waiting', 'v=2 waits');
    b.send({ t: 'rendezvous', code: 'MINV2', v: 3 });
    assert((await b.next()).t === 'paired', 'v=3 pairs with it');
    a.close(); b.close();
    await waitRooms(port, 0);
  });

  // A page that redials sends the same id: its stale seat (a socket that died
  // without the server hearing, e.g. a phone that suspended the tab) is
  // dropped, never paired with or counted as a third peer
  // (tools/formal/WebState/LinkPairing.lean, bug_paired_with_own_ghost).
  console.log('a redialing page takes back its own stale seat:');
  await withServer(PORT2, { SIGNAL_STATS: '1' }, async (port) => {
    const A = 'pageA0000000001', B = 'pageB0000000001';
    // While waiting: the new socket waits in the stale one's place.
    {
      const a1 = await wsConnect(port);
      a1.send({ t: 'rendezvous', code: 'GHOST1', id: A });
      assert((await a1.next()).t === 'waiting', 'A waits on its first socket');
      const a2 = await wsConnect(port);
      a2.send({ t: 'rendezvous', code: 'GHOST1', id: A });
      assert((await a2.next()).t === 'waiting', 'A\'s redial waits, not paired with its own seat');
      await sleep(100);
      assert(a1.isClosed, 'the stale socket is closed');
      assert((await liveRooms(port)) === 1, 'still one room, held by the redial');
      const b = await wsConnect(port);
      b.send({ t: 'rendezvous', code: 'GHOST1', id: B });
      const ap = await a2.next(), bp = await b.next();
      assert(ap.t === 'paired' && ap.role === 'host', 'A\'s redial pairs as host');
      assert(bp.t === 'paired' && bp.role === 'guest', 'B pairs as guest');
      a2.close(); b.close();
      await waitRooms(port, 0);
    }
    // While paired with the stale seat: the friend is told, the redial waits,
    // and the friend's own redial pairs with it.
    {
      const a1 = await wsConnect(port);
      a1.send({ t: 'rendezvous', code: 'GHOST2', id: A });
      await a1.next(); // waiting
      const b1 = await wsConnect(port);
      b1.send({ t: 'rendezvous', code: 'GHOST2', id: B });
      assert((await b1.next()).role === 'guest', 'B pairs with A\'s first socket');
      const a2 = await wsConnect(port);
      a2.send({ t: 'rendezvous', code: 'GHOST2', id: A });
      assert((await a2.next()).t === 'waiting', 'A\'s redial is not "in use": it waits');
      assert((await b1.next()).t === 'peer-closed', 'B, paired with the stale seat, is told');
      const b2 = await wsConnect(port);
      b2.send({ t: 'rendezvous', code: 'GHOST2', id: B });
      assert((await b2.next()).role === 'guest', 'B\'s rendezvous again pairs with the redial');
      assert((await a2.next()).role === 'host', 'A\'s redial is the host');
      a1.close(); b1.close();
      await sleep(100);
      assert((await liveRooms(port)) === 1, 'the stale sockets closing leaves the new pair alone');
      a2.close(); b2.close();
      await waitRooms(port, 0);
    }
    // A different page on a full code is still turned away.
    {
      const a = await wsConnect(port), b = await wsConnect(port), c = await wsConnect(port);
      a.send({ t: 'rendezvous', code: 'GHOST3', id: A }); await a.next();
      b.send({ t: 'rendezvous', code: 'GHOST3', id: B }); await a.next(); await b.next();
      c.send({ t: 'rendezvous', code: 'GHOST3', id: 'pageC0000000001' });
      const m = await c.next();
      assert(m.t === 'error' && /in use/.test(m.msg), 'a third page is still "in use"');
      a.close(); b.close(); c.close();
      await waitRooms(port, 0);
    }
  });

  // A goodbye note (POST /bye): a page ending a session while its link is
  // down leaves it on the retry code, and the redialing friend is told
  // instead of waiting out its give-up (tools/formal/WebState/LinkRedial.lean).
  console.log('goodbye notes on a retry code:');
  await withServer(PORT2, { SIGNAL_STATS: '1' }, async (port) => {
    const A = 'pageA0000000001', B = 'pageB0000000001';
    const bye = (code, id, why) => httpReq(port, 'POST', '/bye', { code, id, why },
      { 'Content-Type': 'text/plain;charset=UTF-8' });
    // The friend waiting on the code is told at once; a later rendezvous too.
    {
      const b = await wsConnect(port);
      b.send({ t: 'rendezvous', code: 'RSNOTE0000000001', id: B });
      assert((await b.next()).t === 'waiting', 'B waits on the retry code');
      const r = await bye('RSNOTE0000000001', A, 'left');
      assert(r.status === 204, 'POST /bye with a text/plain JSON body is taken (204)');
      const m = await b.next();
      assert(m.t === 'bye' && m.why === 'left', 'the waiting friend gets {"t":"bye","why":"left"}');
      await sleep(100);
      assert(b.isClosed, 'and its socket is closed');
      assert((await liveRooms(port)) === 0, 'the room is gone');
      const b2 = await wsConnect(port);
      b2.send({ t: 'rendezvous', code: 'rsnote0000000001', id: B });
      const m2 = await b2.next();
      assert(m2.t === 'bye' && m2.why === 'left', 'a later rendezvous (any case) gets the goodbye, not a room');
      await sleep(100);
      assert(b2.isClosed && (await liveRooms(port)) === 0, 'closed, and no room made');
      const a = await wsConnect(port);
      a.send({ t: 'rendezvous', code: 'RSNOTE0000000001', id: A });
      assert((await a.next()).t === 'waiting', 'the leaver\'s own page id is not turned away');
      a.close();
      await waitRooms(port, 0);
    }
    // The leaver's own seat, paired with the friend, still held (its close
    // not yet seen): dropped without a word, the friend told.
    {
      const a1 = await wsConnect(port);
      a1.send({ t: 'rendezvous', code: 'RSNOTE0000000002', id: A });
      await a1.next(); // waiting
      const b = await wsConnect(port);
      b.send({ t: 'rendezvous', code: 'RSNOTE0000000002', id: B });
      await a1.next(); await b.next(); // paired
      await bye('RSNOTE0000000002', A, 'gave-up');
      const m = await b.next();
      assert(m.t === 'bye' && m.why === 'gave-up', 'the friend paired with the leaver\'s stale seat is told, with the reason');
      await sleep(100);
      assert(a1.isClosed, 'the leaver\'s stale seat is closed');
      let quiet = false;
      try { await a1.next(50); } catch { quiet = true; }
      assert(quiet, 'without a goodbye of its own');
      assert((await liveRooms(port)) === 0, 'the room is gone');
    }
    // Typed codes take no notes; bad bodies and methods are refused.
    {
      assert((await bye('PIKA', A, 'left')).status === 400, 'a short (typed) code takes no note');
      const p = await wsConnect(port);
      p.send({ t: 'rendezvous', code: 'PIKA', id: B });
      assert((await p.next()).t === 'waiting', 'and a rendezvous on it still waits');
      p.close();
      const r = await httpReq(port, 'POST', '/bye', null, {});
      assert(r.status === 400, 'an empty body is refused');
      assert((await httpReq(port, 'GET', '/bye', null, {})).status === 404, 'GET /bye is not a route');
      await waitRooms(port, 0);
    }
  });
  console.log('goodbye notes: expiry, origin, rate limit:');
  await withServer(PORT2, { SIGNAL_NOTE_TTL_MS: '300', SIGNAL_ALLOWED_ORIGINS: 'https://dingbat.gg' },
    async (port) => {
      const post = (code, headers = {}) => httpReq(port, 'POST', '/bye',
        { code, id: 'pageA0000000001', why: 'left' }, headers);
      assert((await post('RSNOTE0000000003', { Origin: 'https://evil.example' })).status === 403,
        'a foreign Origin is refused');
      const r = await post('RSNOTE0000000003', { Origin: 'https://dingbat.gg' });
      assert(r.status === 204 && r.headers['access-control-allow-origin'] === 'https://dingbat.gg',
        'the site\'s Origin is taken, with CORS');
      await sleep(400);
      const b = await wsConnect(port);
      b.send({ t: 'rendezvous', code: 'RSNOTE0000000003', id: 'pageB0000000001' });
      assert((await b.next()).t === 'waiting', 'an expired note turns no one away');
      b.close();
      let last = 0;
      for (let i = 0; i < 9; i++) last = (await post('RSNOTE00000000' + (10 + i))).status;
      assert(last === 204, 'ten notes a minute from one address are taken');
      assert((await post('RSNOTE0000000099')).status === 429, 'the eleventh is rate-limited');
    });

  // A friend that stops reading (a phone gone to the background) while both
  // its own pongs and the relay queue up for it: every frame it reads later
  // is whole, never two frames' bytes woven together. A server may hang up on
  // it once too much waits for it (the Rust one does past 64 KiB); one that
  // keeps it delivers every frame.
  console.log('frames to a slow reader stay whole:');
  await withServer(PORT2, {}, async (port) => {
    const [a, b] = await pairUp(port, 'SLOWRD');
    b.pause();
    for (let i = 0; i < 200; i++) b.sendFrame(0x9, Buffer.alloc(60000, 0x41 + (i % 26)));
    await sleep(1000);
    for (const ch of 'xyz') a.send({ t: 'sdp', d: ch.repeat(50000) });
    await sleep(1000);
    b.resume();
    let sdps = 0;
    const until = Date.now() + 15000;
    while (Date.now() < until && !(sdps === 3 && b.pongs === 200) && !b.isClosed) {
      try { if (/^(x+|y+|z+)$/.test((await b.next(200)).d)) sdps++; } catch {}
    }
    const all = sdps === 3 && b.pongs === 200;
    assert(b.badFrames === 0 && (all || b.isClosed),
      `every frame arrives whole, then all of them or a hang-up (${sdps} sdp, ${b.pongs} pongs, ` +
      `${b.badFrames} torn, ${all ? 'all' : b.isClosed ? 'hung up' : 'neither'})`);
    a.close(); b.close();
  });

  // A JSON null is a message without a type, not a crash.
  console.log('JSON null before pairing:');
  await withServer(PORT2, {}, async (port) => {
    const c = await wsConnect(port);
    c.sendRaw('null');
    const m = await c.next();
    assert(m.t === 'error' && /expected rendezvous/.test(m.msg), 'null is "expected rendezvous"');
    assert(/Connect via WebSocket/.test(await httpGet(port)), 'and the server still answers');
  });

  // A socket that resets right behind a message the server answers makes
  // that answer fail to send; the socket must still give back its per-IP slot.
  console.log('a failed send frees the per-IP slot:');
  await withServer(PORT2, {}, async (port) => {
    const xff = 'X-Forwarded-For: 192.0.2.77\r\n';
    for (let i = 0; i < 20; i++) {
      const c = await wsConnect(port, xff);
      c.sendRaw('{"t":"nope"}');
      c.reset();
      await sleep(20);
    }
    await sleep(300);
    const held = [];
    for (let i = 0; i < 8; i++) held.push(await wsConnect(port, xff));
    let refused = 0;
    for (const c of held) {
      try { if (/too many connections/.test((await c.next(300)).msg)) refused++; } catch {}
    }
    assert(refused === 0, `8 new sockets from that address are let in (${refused} refused)`);
    for (const c of held) c.close();
  });

  if (failures) { console.error(`\n${failures} assertion(s) failed`); process.exit(1); }
  console.log('\nall signaling room-lifecycle and token-broker tests passed');
}

run().catch((e) => { console.error(e); process.exit(1); });
