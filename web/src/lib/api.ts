// The desktop UI's calls to the local server.
export interface MediaItem {
  id: number;
  hash: string;
  size: number;
  rel_path: string;
  original_name: string;
  kind: 'photo' | 'video';
  taken_at: string;
  camera: string | null;
  source: string;
  imported_at: string;
  missing: boolean;
}

export interface Layout {
  folder: string;
  file: string;
}

export interface AppState {
  library: string;
  stats: { photos: number; videos: number; bytes: number; missing: number; first: string | null; last: string | null };
  layout: Layout;
  tokens: { name: string; about: string }[];
  phone: { urls: string[]; qr: string };
  open_uploads: { id: string; name: string; size: number; received: number; device: string }[];
  version: string;
}

export type ServerEvent =
  | { type: 'phone_seen'; device: string }
  | { type: 'skipped'; device: string; count: number }
  | { type: 'upload_progress'; id: string; name: string; device: string; received: number; size: number }
  | { type: 'imported'; item: MediaItem; device: string }
  | { type: 'duplicate'; name: string; existing: MediaItem; device: string }
  | { type: 'failed'; name: string; error: string; device: string }
  | { type: 'task'; kind: string; done: number; total: number; label: string }
  | { type: 'task_done'; kind: string; summary: string }
  | { type: 'library_changed' }
  | { type: 'devices'; devices: DeviceView[] }
  | { type: 'phone_send'; device: string; state: 'sending' | 'done' | 'error'; done: number; total: number; message: string | null };

export interface PhoneSet {
  device: string;
  name: string;
  mode: 'folder' | 'device';
  include: string[];
  folder: string | null;
}

export interface PhonesInfo {
  sets: (PhoneSet & { missing: number; missing_bytes: number; connected: boolean })[];
  folders: { path: string; depth: number; count: number; bytes: number }[];
  devices: { id: string; name: string; apple: boolean; can_put: boolean; default_folder: string }[];
  phone_dest: string;
  windows: boolean;
}

export interface DeviceView {
  id: string;
  name: string;
  kind: 'phone' | 'drive';
  state: 'scanning' | 'ready' | 'importing' | 'error';
  total: number;
  new: number;
  done: number;
  folders_done: number;
  folders_known: number;
  message: string | null;
  auto: boolean;
}

export interface WatchFolder {
  path: string;
  label: string;
  take: boolean;
}

async function req<T>(method: string, path: string, body?: unknown): Promise<T> {
  const res = await fetch(path, {
    method,
    headers: body === undefined ? {} : { 'content-type': 'application/json' },
    body: body === undefined ? undefined : JSON.stringify(body),
  });
  if (!res.ok) {
    const e = await res.json().catch(() => ({}));
    throw new Error(e.error ?? `HTTP ${res.status}`);
  }
  if (res.status === 204 || res.status === 202) return undefined as T;
  return res.json();
}

export const api = {
  state: () => req<AppState>('GET', '/api/state'),
  media: (offset = 0, limit = 500) => req<MediaItem[]>('GET', `/api/media?offset=${offset}&limit=${limit}`),
  preview: (l: Layout) => req<{ error?: string; moves?: number; samples?: { id: number; from: string; to: string }[] }>('POST', '/api/layout/preview', l),
  setLayout: (l: Layout) => req<void>('PUT', '/api/layout', l),
  reorganize: (l: Layout) => req<void>('POST', '/api/reorganize', l),
  scan: () => req<{ indexed: number; already_known: number; duplicates: { path: string; same_as: string }[]; missing: number; skipped: number }>('POST', '/api/scan'),
  pickFolder: () => req<{ path: string | null }>('POST', '/api/pick-folder'),
  importFolder: (path: string) => req<void>('POST', '/api/import-folder', { path }),
  switchLibrary: (path: string) => req<void>('POST', '/api/library', { path }),
  resetPairing: () => req<void>('POST', '/api/pairing/reset'),
  devices: () => req<DeviceView[]>('GET', '/api/devices'),
  scanDevice: (id: string) => req<void>('POST', '/api/devices/scan', { id }),
  importDevice: (id: string) => req<void>('POST', '/api/devices/import', { id }),
  autoDevice: (id: string, on: boolean) => req<void>('POST', '/api/devices/auto', { id, on }),
  watchFolders: () => req<{ folders: WatchFolder[]; inbox: string; bluetooth_here: boolean }>('GET', '/api/watch-folders'),
  setWatchFolders: (f: WatchFolder[]) => req<void>('PUT', '/api/watch-folders', f),
  bluetoothReceive: () => req<void>('POST', '/api/bluetooth/receive'),
  phones: () => req<PhonesInfo>('GET', '/api/phones'),
  setPhones: (sets: PhoneSet[]) => req<void>('PUT', '/api/phones', sets),
  sendToPhone: (device: string, open_apple: boolean) => req<void>('POST', '/api/phones/send', { device, open_apple }),
  openAppleDevices: () => req<void>('POST', '/api/phones/open-apple'),
  reveal: (id: number) => req<void>('POST', `/api/reveal/${id}`),
  thumb: (id: number) => `/api/thumb/${id}`,
  file: (id: number) => `/api/file/${id}`,
};

export function events(on: (e: ServerEvent) => void): () => void {
  let es: EventSource | null = null;
  let closed = false;
  const open = () => {
    es = new EventSource('/api/events');
    es.onmessage = (m) => on(JSON.parse(m.data));
    es.onerror = () => {
      es?.close();
      if (!closed) setTimeout(open, 1500);
    };
  };
  open();
  return () => {
    closed = true;
    es?.close();
  };
}
