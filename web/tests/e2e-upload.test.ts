// End to end: the phone uploader (this TypeScript) against the real `foto`
// server binary, through a network that drops requests, loses answers,
// damages a chunk, and a server that is killed and restarted mid-transfer.
//
//   FOTO_BIN=../target/release/foto npx tsx --test tests/e2e-upload.test.ts
//
// Slow (starts the server); not part of the fast suite.
import { test } from 'node:test';
import assert from 'node:assert/strict';
import { spawn, type ChildProcess } from 'node:child_process';
import { mkdtempSync, readFileSync, readdirSync, statSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { createHash, randomBytes } from 'node:crypto';
import { Uploader } from '../src/lib/uploader';

const BIN = process.env.FOTO_BIN ?? '../target/release/foto';
const PORT = 47000 + Math.floor(Math.random() * 900);
const BASE = `http://127.0.0.1:${PORT}`;

function startServer(home: string, lib: string): Promise<ChildProcess> {
  const p = spawn(BIN, ['--library', lib, '--port', String(PORT), '--no-open'], {
    env: { ...process.env, HOME: home, XDG_CONFIG_HOME: join(home, 'cfg'), APPDATA: join(home, 'cfg') },
    stdio: ['ignore', 'pipe', 'inherit'],
  });
  return new Promise((ok, bad) => {
    p.stdout!.on('data', (d: Buffer) => d.toString().includes('Phone:') && ok(p));
    p.on('exit', (c) => bad(new Error(`server exited ${c}`)));
  });
}

function token(home: string): string {
  return JSON.parse(readFileSync(join(home, 'cfg', 'Foto', 'config.json'), 'utf8')).token;
}

function walk(dir: string): string[] {
  return readdirSync(dir).flatMap((n) => {
    const p = join(dir, n);
    if (n === '.foto') return [];
    return statSync(p).isDirectory() ? walk(p) : [p];
  });
}

test('uploads survive a hostile network and a server restart', async () => {
  const home = mkdtempSync(join(tmpdir(), 'foto-e2e-'));
  const lib = join(home, 'Library');
  let server = await startServer(home, lib);
  try {

  const files = [
    new File([randomBytes(9 * 1024 * 1024 + 123)], 'VID_0001.mp4', { lastModified: 1_700_000_000_000 }),
    new File([randomBytes(300_000)], 'IMG_0002.jpg', { lastModified: 1_700_000_100_000 }),
    new File([randomBytes(50_000)], 'IMG_0003.png', { lastModified: 1_700_000_200_000 }),
    new File(['not a photo'], 'notes.txt'),
  ];
  // The same bytes as IMG_0002 under another name: must not be stored twice.
  const copy = new File([await files[1].arrayBuffer()], 'IMG_0002 copy.jpg', { lastModified: 5 });

  let puts = 0;
  let restarted = false;
  const hostile: typeof fetch = async (url, init) => {
    const isPut = init?.method === 'PUT';
    if (isPut) {
      puts++;
      if (puts % 4 === 2 && puts !== 6) throw new TypeError('network down'); // never arrives
      if (process.env.E2E_LOG) console.error('put', puts, Object.prototype.toString.call(init?.body));
      if (puts === 3 && init?.body instanceof Uint8Array) {
        const damaged = new Uint8Array(init.body);
        damaged[10] ^= 0xff; // damaged on the way: the server must refuse it
        const r = await fetch(url, { ...init, body: damaged });
        if (process.env.E2E_LOG) console.error('damaged ->', r.status);
        return r;
      }
      if (puts === 6 && !restarted) {
        // The computer restarts mid-transfer.
        restarted = true;
        server.kill('SIGKILL');
        await new Promise((r) => setTimeout(r, 300));
        server = await startServer(home, lib);
        throw new TypeError('connection reset');
      }
    }
    const res = await fetch(url, init);
    if (process.env.E2E_LOG) console.error(init?.method, String(url).replace(BASE, ''), res.status);
    if (isPut && puts % 5 === 0) throw new TypeError('answer lost'); // arrived, answer never seen
    return res;
  };

  const up = new Uploader({
    token: token(home),
    device: 'Test Phone',
    base: BASE,
    fetch: hostile,
    chunkSize: 1024 * 1024,
    backoff: () => 50,
  });
  up.add([...files, copy]);
  await up.run();

  const states = Object.fromEntries(up.items.map((i) => [i.file.name, i.state]));
  assert.equal(states['notes.txt'], 'unsupported');
  assert.equal(states['VID_0001.mp4'], 'done');
  assert.equal(states['IMG_0003.png'], 'done');
  // One of the two identical files is stored, the other found to be a duplicate.
  assert.deepEqual([states['IMG_0002.jpg'], states['IMG_0002 copy.jpg']].sort(), ['done', 'duplicate']);
  assert.ok(restarted);

  const stored = walk(lib);
  assert.equal(stored.length, 3, `stored: ${stored.join(', ')}`);
  const digest = (b: Buffer | ArrayBuffer) => createHash('sha256').update(Buffer.from(b as ArrayBuffer)).digest('hex');
  const want = new Set(await Promise.all(files.slice(0, 3).map(async (f) => digest(await f.arrayBuffer()))));
  for (const p of stored) assert.ok(want.has(digest(readFileSync(p))), `${p} is byte-identical to a sent file`);

  // Sending everything again sends nothing: the phone check finds them all.
  const again = new Uploader({ token: token(home), device: 'Test Phone', base: BASE, backoff: () => 50 });
  again.add(files.slice(0, 3));
  await again.run();
  assert.deepEqual(again.items.map((i) => i.state), ['known', 'known', 'known']);
  } finally {
    server.kill();
  }
});
