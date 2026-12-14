// Sends files from the phone to the computer, and does not give up.
//
// 1. Fingerprint every file (first and last 64 KiB) and ask the computer which
//    it probably has; those are not sent at all.
// 2. Open an upload per file. The computer answers how many bytes it already
//    holds, so a file cut off earlier (lost Wi-Fi, closed page, restarted
//    computer) goes on from there.
// 3. Send checksummed chunks. Network trouble: wait and try again, forever,
//    with growing pauses. A damaged chunk is sent again. A chunk sent twice is
//    answered with where to go on.
// 4. Finish with the hash of the whole file; the computer compares it with
//    what it wrote and stores the file, or reports it as already there.
import { createBLAKE3, hashChunk, quickFingerprint } from './fingerprint';
import { isMedia } from './media';

export type ItemState =
  | 'queued' // waiting for its fingerprint
  | 'known' // the computer already has it: not sent
  | 'ready' // to be sent
  | 'sending'
  | 'verifying'
  | 'done' // stored
  | 'duplicate' // the computer found it already had these bytes
  | 'failed'
  | 'unsupported';

export interface UploadFile {
  name: string;
  size: number;
  lastModified: number;
  slice(start: number, end: number): { arrayBuffer(): Promise<ArrayBuffer> };
}

export interface Item {
  file: UploadFile;
  key: string;
  quick?: string;
  state: ItemState;
  sent: number;
  error?: string;
  path?: string;
}

export interface Status {
  /** Waiting for the network to come back. */
  waiting: boolean;
  /** The pairing is no longer valid: the QR code must be scanned again. */
  unpaired: boolean;
  running: boolean;
}

export interface Options {
  token: string;
  device: string;
  base?: string;
  fetch?: typeof fetch;
  chunkSize?: number;
  parallel?: number;
  onChange?: () => void;
  /** Pause between retries, from attempt number (tests make it instant). */
  backoff?: (attempt: number) => number;
}

class HttpError extends Error {
  constructor(public status: number, public body: any) {
    super(body?.error ?? `HTTP ${status}`);
  }
}
class Unpaired extends Error {}

export const DEFAULT_CHUNK = 4 * 1024 * 1024;

export class Uploader {
  items: Item[] = [];
  status: Status = { waiting: false, unpaired: false, running: false };
  private opts: Required<Omit<Options, 'onChange'>> & { onChange: () => void };
  private stopped = false;

  constructor(opts: Options) {
    this.opts = {
      base: '',
      fetch: globalThis.fetch.bind(globalThis),
      chunkSize: DEFAULT_CHUNK,
      parallel: 2,
      onChange: () => {},
      backoff: (n: number) => Math.min(15000, 500 * 2 ** Math.min(n, 5)),
      ...opts,
    } as any;
  }

  get totals() {
    const t = { files: 0, known: 0, done: 0, duplicate: 0, failed: 0, bytes: 0, sentBytes: 0, unsupported: 0 };
    for (const it of this.items) {
      if (it.state === 'unsupported') {
        t.unsupported++;
        continue;
      }
      t.files++;
      if (it.state === 'known') t.known++;
      else {
        t.bytes += it.file.size;
        t.sentBytes += it.state === 'done' || it.state === 'duplicate' ? it.file.size : it.sent;
      }
      if (it.state === 'done') t.done++;
      if (it.state === 'duplicate') t.duplicate++;
      if (it.state === 'failed') t.failed++;
    }
    return t;
  }

  add(files: UploadFile[]) {
    const have = new Set(this.items.map((i) => i.key));
    for (const file of files) {
      const key = `${file.name}|${file.size}|${file.lastModified}`;
      if (have.has(key)) continue;
      have.add(key);
      this.items.push({ file, key, state: isMedia(file.name) ? 'queued' : 'unsupported', sent: 0 });
    }
    this.changed();
  }

  setDevice(name: string) {
    this.opts.device = name;
  }

  stop() {
    this.stopped = true;
  }

  /** Retries failed files too. */
  retryFailed() {
    for (const it of this.items) if (it.state === 'failed') Object.assign(it, { state: 'ready', error: undefined });
    this.changed();
  }

  async run(): Promise<void> {
    if (this.status.running) return;
    this.stopped = false;
    this.status.running = true;
    this.changed();
    try {
      await this.check();
      const workers = Array.from({ length: this.opts.parallel }, () => this.worker());
      await Promise.all(workers);
    } catch (e) {
      if (!(e instanceof Unpaired)) throw e;
    } finally {
      this.status.running = false;
      this.status.waiting = false;
      this.changed();
    }
  }

  private changed() {
    this.opts.onChange();
  }

  private async check() {
    const queued = this.items.filter((i) => i.state === 'queued');
    for (let i = 0; i < queued.length && !this.stopped; i += 40) {
      const batch = queued.slice(i, i + 40);
      for (const it of batch) it.quick = await quickFingerprint(it.file);
      const res = await this.call('POST', '/m/check', { device: this.opts.device, files: batch.map((it) => ({ size: it.file.size, quick: it.quick })) });
      batch.forEach((it, j) => (it.state = res.known[j] ? 'known' : 'ready'));
      this.changed();
    }
  }

  private async worker() {
    while (!this.stopped) {
      const it = this.items.find((i) => i.state === 'ready');
      if (!it) return;
      it.state = 'sending';
      this.changed();
      await this.send(it, 0);
    }
  }

  private async send(it: Item, restarts: number): Promise<void> {
    const { chunkSize } = this.opts;
    try {
      const f = it.file;
      const up = await this.call('POST', '/m/uploads', {
        key: it.key,
        name: f.name,
        size: f.size,
        last_modified: f.lastModified || null,
        quick: it.quick ?? (await quickFingerprint(f)),
        device: this.opts.device,
      });
      const whole = await createBLAKE3();
      whole.init();
      let hashedTo = 0;
      const feedTo = async (to: number) => {
        // The whole-file hash must cover exactly the bytes before `to`.
        if (to < hashedTo) {
          whole.init();
          hashedTo = 0;
        }
        while (hashedTo < to) {
          const end = Math.min(to, hashedTo + chunkSize);
          whole.update(new Uint8Array(await f.slice(hashedTo, end).arrayBuffer()));
          hashedTo = end;
        }
      };
      let offset: number = up.received;
      it.sent = offset;
      this.changed();
      let damaged = 0;
      while (offset < f.size) {
        if (this.stopped) return;
        await feedTo(offset);
        const end = Math.min(f.size, offset + chunkSize);
        const bytes = new Uint8Array(await f.slice(offset, end).arrayBuffer());
        try {
          const res = await this.call('PUT', `/m/uploads/${up.id}?offset=${offset}`, bytes, { 'x-chunk-hash': await hashChunk(bytes) });
          whole.update(bytes);
          hashedTo = end;
          offset = res.received;
        } catch (e) {
          if (e instanceof HttpError && e.status === 409 && typeof e.body?.received === 'number') {
            offset = e.body.received; // the computer already has more (or less): go on from there
          } else if (e instanceof HttpError && e.status === 422 && damaged < 5) {
            damaged++;
          } else {
            throw e;
          }
        }
        it.sent = offset;
        this.changed();
      }
      await feedTo(f.size);
      it.state = 'verifying';
      this.changed();
      const out = await this.call('POST', `/m/uploads/${up.id}/finish`, { hash: whole.digest('hex') });
      if (out.status === 'imported') {
        it.state = 'done';
        it.path = out.item.rel_path;
      } else {
        it.state = 'duplicate';
        it.path = out.existing.rel_path;
      }
      it.sent = f.size;
    } catch (e) {
      if (e instanceof Unpaired) throw e;
      if (e instanceof HttpError && (e.status === 404 || (e.status === 422 && e.body?.corrupt)) && restarts < 2) {
        // The upload was dropped, or the whole file arrived damaged: start it over.
        it.sent = 0;
        return this.send(it, restarts + 1);
      }
      it.state = 'failed';
      it.error = e instanceof Error ? e.message : String(e);
    }
    this.changed();
  }

  /** One request, retried through network trouble until it gets an answer. */
  private async call(method: string, path: string, body: any, headers: Record<string, string> = {}): Promise<any> {
    const binary = body instanceof Uint8Array;
    for (let attempt = 0; ; attempt++) {
      let res: Response;
      try {
        res = await this.opts.fetch(this.opts.base + path, {
          method,
          headers: {
            'x-foto-token': this.opts.token,
            ...(binary ? { 'content-type': 'application/octet-stream' } : { 'content-type': 'application/json' }),
            ...headers,
          },
          body: binary ? (body as BodyInit) : JSON.stringify(body),
        });
      } catch {
        // No answer at all: Wi-Fi gone, computer asleep, server restarting.
        if (!this.status.waiting) {
          this.status.waiting = true;
          this.changed();
        }
        await sleep(this.opts.backoff(attempt));
        if (this.stopped) throw new Error('stopped');
        continue;
      }
      if (this.status.waiting) {
        this.status.waiting = false;
        this.changed();
      }
      if (res.status >= 500 || res.status === 408 || res.status === 429) {
        await sleep(this.opts.backoff(attempt));
        continue;
      }
      const data = await res.json().catch(() => ({}));
      if (res.status === 401) {
        this.status.unpaired = true;
        this.stopped = true;
        this.changed();
        throw new Unpaired();
      }
      if (!res.ok) throw new HttpError(res.status, data);
      return data;
    }
  }
}

function sleep(ms: number) {
  return new Promise((r) => setTimeout(r, ms));
}
