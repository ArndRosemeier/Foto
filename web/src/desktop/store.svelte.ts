// Shared desktop state: the library, transfers in flight, toasts.
import { api, events, type AppState, type DeviceView, type MediaItem, type ServerEvent } from '../lib/api';

export interface Transfer {
  id: string;
  name: string;
  device: string;
  received: number;
  size: number;
  state: 'sending' | 'done' | 'duplicate' | 'failed';
  note?: string;
  at: number;
}

export interface Toast {
  id: number;
  kind: 'ok' | 'info' | 'bad';
  text: string;
}

class Store {
  app = $state<AppState | null>(null);
  items = $state<MediaItem[]>([]);
  loaded = $state(false);
  /** Ids that arrived while the app was open: they get an entrance animation. */
  fresh = $state(new Set<number>());
  transfers = $state<Transfer[]>([]);
  phones = $state<Record<string, number>>({});
  /** Files phones did not send because the library already had them. */
  skipped = $state(0);
  devices = $state<DeviceView[]>([]);
  toasts = $state<Toast[]>([]);
  /** Putting photos onto phones, by device. */
  sends = $state<Record<string, { state: 'sending' | 'done' | 'error'; done: number; total: number; message: string | null }>>({});
  /** The last folder import's result. */
  lastImport = $state<string | null>(null);
  task = $state<{ kind: string; done: number; total: number; label: string } | null>(null);
  private toastId = 0;

  async refresh() {
    this.app = await api.state();
  }

  async loadItems() {
    const all: MediaItem[] = [];
    for (let off = 0; ; off += 2000) {
      const page = await api.media(off, 2000);
      all.push(...page);
      if (page.length < 2000) break;
    }
    this.items = all;
    this.loaded = true;
  }

  toast(kind: Toast['kind'], text: string) {
    const id = ++this.toastId;
    this.toasts = [...this.toasts, { id, kind, text }];
    setTimeout(() => (this.toasts = this.toasts.filter((t) => t.id !== id)), 4200);
  }

  private upsertTransfer(key: string, patch: Partial<Transfer> & { name: string; device: string }) {
    const i = this.transfers.findIndex((t) => t.id === key);
    if (i >= 0) this.transfers[i] = { ...this.transfers[i], ...patch, at: Date.now() };
    else
      this.transfers = [
        { id: key, received: 0, size: 0, state: 'sending', ...patch, at: Date.now() } as Transfer,
        ...this.transfers,
      ].slice(0, 200);
  }

  private byName(name: string, device: string) {
    return this.transfers.find((t) => t.name === name && t.device === device && t.state === 'sending')?.id ?? `${device}/${name}/${Date.now()}`;
  }

  handle(e: ServerEvent) {
    switch (e.type) {
      case 'phone_seen':
        this.phones = { ...this.phones, [e.device]: Date.now() };
        this.toast('info', `${e.device} connected`);
        break;
      case 'skipped':
        this.skipped += e.count;
        this.phones = { ...this.phones, [e.device]: Date.now() };
        break;
      case 'upload_progress':
        this.phones = { ...this.phones, [e.device]: Date.now() };
        this.upsertTransfer(e.id, { name: e.name, device: e.device, received: e.received, size: e.size, state: 'sending' });
        break;
      case 'imported': {
        const it = e.item;
        this.upsertTransfer(this.byName(it.original_name, e.device), { name: it.original_name, device: e.device, received: it.size, size: it.size, state: 'done', note: it.rel_path });
        if (!this.items.some((x) => x.id === it.id)) {
          this.items = [it, ...this.items].sort((a, b) => (a.taken_at < b.taken_at ? 1 : a.taken_at > b.taken_at ? -1 : b.id - a.id));
          this.fresh = new Set([...this.fresh, it.id]);
        }
        if (this.app) {
          if (it.kind === 'photo') this.app.stats.photos++;
          else this.app.stats.videos++;
          this.app.stats.bytes += it.size;
        }
        break;
      }
      case 'duplicate':
        this.upsertTransfer(this.byName(e.name, e.device), { name: e.name, device: e.device, received: e.existing.size, size: e.existing.size, state: 'duplicate', note: `Already in the library as ${e.existing.rel_path}` });
        break;
      case 'failed':
        this.upsertTransfer(this.byName(e.name, e.device), { name: e.name, device: e.device, state: 'failed', note: e.error });
        this.toast('bad', `${e.name}: ${e.error}`);
        break;
      case 'task':
        this.task = { kind: e.kind, done: e.done, total: e.total, label: e.label };
        break;
      case 'task_done':
        this.task = null;
        if (e.kind === 'import') this.lastImport = e.summary;
        this.toast('ok', e.summary);
        break;
      case 'devices': {
        const before = new Set(this.devices.map((d) => d.id));
        for (const d of e.devices) if (!before.has(d.id)) this.toast('info', `${d.name} plugged in`);
        this.devices = e.devices;
        break;
      }
      case 'phone_send':
        this.sends[e.device] = { state: e.state, done: e.done, total: e.total, message: e.message };
        if (e.state === 'done' && e.message) this.toast('ok', e.message);
        if (e.state === 'error' && e.message) this.toast('bad', e.message);
        break;
      case 'library_changed':
        this.refresh();
        this.loadItems();
        break;
    }
  }

  start() {
    this.refresh();
    this.loadItems();
    api.devices().then((d) => (this.devices = d));
    return events((e) => this.handle(e));
  }
}

export const store = new Store();
