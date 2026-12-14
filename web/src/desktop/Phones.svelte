<script lang="ts">
  import { onMount, untrack } from 'svelte';
  import { fly, fade, scale, slide } from 'svelte/transition';
  import { api, type PhoneSet, type PhonesInfo } from '../lib/api';
  import { formatBytes } from '../lib/media';
  import { store } from './store.svelte';

  let info = $state<PhonesInfo | null>(null);
  let error = $state<string | null>(null);
  let open = $state<Record<string, boolean>>({});
  let hintFor = $state<string | null>(null);

  async function load() {
    try {
      info = await api.phones();
      error = null;
    } catch (e) {
      error = (e as Error).message;
    }
  }
  onMount(load);

  // Reload counts when a phone comes or goes, or a send finishes.
  $effect(() => {
    void store.devices.length;
    void Object.values(store.sends).filter((s) => s.state !== 'sending').length;
    untrack(load);
  });

  interface Row {
    id: string;
    name: string;
    apple: boolean;
    canPut: boolean;
    connected: boolean;
    set: PhoneSet | null;
    missing: number;
    missingBytes: number;
    defaultFolder: string;
  }

  const rows = $derived.by<Row[]>(() => {
    if (!info) return [];
    const out = new Map<string, Row>();
    for (const d of info.devices)
      out.set(d.id, { id: d.id, name: d.name, apple: d.apple, canPut: d.can_put, connected: true, set: null, missing: 0, missingBytes: 0, defaultFolder: d.default_folder });
    for (const s of info.sets) {
      const r = out.get(s.device);
      const row: Row = r ?? { id: s.device, name: s.name, apple: s.mode === 'folder', canPut: false, connected: false, set: null, missing: 0, missingBytes: 0, defaultFolder: s.folder ?? '' };
      row.set = { device: s.device, name: s.name, mode: s.mode, include: s.include, folder: s.folder };
      row.missing = s.missing;
      row.missingBytes = s.missing_bytes;
      out.set(s.device, row);
    }
    return [...out.values()];
  });

  const years = $derived(info?.folders.filter((f) => f.depth === 0) ?? []);
  const childrenOf = (path: string) => info?.folders.filter((f) => f.depth === 1 && f.path.startsWith(path + '/')) ?? [];

  function setFor(r: Row): PhoneSet {
    return r.set ?? { device: r.id, name: r.name, mode: r.apple || !r.canPut ? 'folder' : 'device', include: [], folder: r.apple || !r.canPut ? r.defaultFolder : null };
  }

  async function save(next: PhoneSet) {
    if (!info) return;
    const sets: PhoneSet[] = info.sets.filter((s) => s.device !== next.device).map((s) => ({ device: s.device, name: s.name, mode: s.mode, include: s.include, folder: s.folder }));
    sets.push(next);
    try {
      await api.setPhones(sets);
      await load();
    } catch (e) {
      store.toast('bad', (e as Error).message);
    }
  }

  const has = (s: PhoneSet, p: string) => s.include.includes(p);
  const covered = (s: PhoneSet, p: string) => s.include.includes('') || s.include.some((i) => i && p.startsWith(i + '/'));

  function toggle(r: Row, path: string) {
    const s = setFor(r);
    let include: string[];
    if (path === '') include = has(s, '') ? [] : [''];
    else if (has(s, path)) include = s.include.filter((i) => i !== path);
    else include = [...s.include.filter((i) => !i.startsWith(path + '/')), path];
    save({ ...s, include });
  }

  function setMode(r: Row, mode: 'folder' | 'device') {
    const s = setFor(r);
    save({ ...s, mode, folder: mode === 'folder' ? s.folder || r.defaultFolder : s.folder });
  }

  let folderEdit = $state<Record<string, string>>({});
  function saveFolder(r: Row) {
    const v = folderEdit[r.id]?.trim();
    if (v) save({ ...setFor(r), folder: v });
  }

  async function send(r: Row) {
    const s = setFor(r);
    if (!r.set) await save(s);
    if (s.mode === 'folder') hintFor = r.id;
    try {
      await api.sendToPhone(r.id, s.mode === 'folder');
    } catch (e) {
      store.toast('bad', (e as Error).message);
    }
  }

  async function openApple() {
    try {
      await api.openAppleDevices();
    } catch (e) {
      store.toast('bad', (e as Error).message);
    }
  }

  const hintRow = $derived(rows.find((r) => r.id === hintFor) ?? null);
  const hintSend = $derived(hintFor ? store.sends[hintFor] : undefined);

  function copy(text: string) {
    navigator.clipboard?.writeText(text).then(() => store.toast('ok', 'Folder path copied'));
  }
</script>

<div class="page">
  <h1>To phone</h1>
  <p class="lead">Put photos from your library back onto a phone. Foto only adds what the phone doesn't have yet, and never removes anything.</p>

  {#if error}
    <div class="card bad" in:fade>{error}</div>
  {:else if info && rows.length === 0}
    <div class="card empty" in:fade>
      <h2>Plug a phone in</h2>
      <p>Connect it with a cable and unlock it. It shows up here and on the Import page.</p>
      <ul>
        <li><b>Android:</b> Foto copies the missing photos straight onto the phone, into <code>{info.phone_dest}</code>.</li>
        <li><b>iPhone:</b> Windows can't write to iPhones, so Foto fills a folder that the Apple Devices app syncs to the phone.</li>
      </ul>
    </div>
  {/if}

  {#each rows as r (r.id)}
    {@const s = setFor(r)}
    {@const sending = store.sends[r.id]}
    <section class="card phone" in:fly={{ y: 14, duration: 400 }}>
      <div class="top">
        <div class="icon" class:busy={sending?.state === 'sending'}>
          <svg viewBox="0 0 24 24"><path d="M8 2h8a2 2 0 0 1 2 2v16a2 2 0 0 1-2 2H8a2 2 0 0 1-2-2V4a2 2 0 0 1 2-2zM11 18h2" /></svg>
        </div>
        <div class="info">
          <div class="name">{r.name} <span class="state" class:on={r.connected}>{r.connected ? 'plugged in' : 'not plugged in'}</span></div>
          {#if sending?.state === 'sending'}
            <div class="line">Adding {sending.done.toLocaleString()} of {sending.total.toLocaleString()}</div>
            <div class="bar"><div style="transform: scaleX({sending.total ? sending.done / sending.total : 0})"></div></div>
          {:else if s.include.length === 0}
            <div class="line">Choose below what belongs on this phone.</div>
          {:else if r.missing > 0}
            <div class="line"><b>{r.missing.toLocaleString()}</b> photos and videos missing on the phone · {formatBytes(r.missingBytes)}</div>
          {:else}
            <div class="line ok">The phone has everything you chose</div>
          {/if}
        </div>
        <div class="actions">
          {#if s.mode === 'folder'}
            <button class="btn primary" disabled={sending?.state === 'sending' || s.include.length === 0} onclick={() => send(r)}>
              {r.missing > 0 ? `Send ${r.missing.toLocaleString()} to ${r.apple ? 'iPhone' : 'phone'}` : 'Open sync steps'}
            </button>
          {:else}
            <button class="btn primary" disabled={!r.connected || sending?.state === 'sending' || r.missing === 0} onclick={() => send(r)}>
              Add {r.missing.toLocaleString()} to phone
            </button>
          {/if}
        </div>
      </div>

      <div class="how">
        {#if r.apple}
          <span class="pill-note">Through Apple Devices</span>
          <span class="sub">iPhones only let Windows read photos. Foto fills a folder, Apple Devices syncs it.</span>
        {:else}
          <label><input type="radio" checked={s.mode === 'device'} disabled={!r.canPut && r.connected} onchange={() => setMode(r, 'device')} /> Copy over the cable into <code>{info?.phone_dest}</code></label>
          <label><input type="radio" checked={s.mode === 'folder'} onchange={() => setMode(r, 'folder')} /> Fill a folder that another app syncs</label>
        {/if}
      </div>

      {#if s.mode === 'folder'}
        <div class="folder">
          <span class="sub">Folder</span>
          <input value={s.folder ?? r.defaultFolder} oninput={(e) => (folderEdit[r.id] = e.currentTarget.value)} onchange={() => saveFolder(r)} spellcheck="false" />
          <button class="btn" onclick={() => copy(s.folder ?? r.defaultFolder)}>Copy</button>
        </div>
      {/if}

      <div class="pick">
        <div class="pick-head">
          <h3>What goes on the phone</h3>
          <label class="all"><input type="checkbox" checked={has(s, '')} onchange={() => toggle(r, '')} /> Everything</label>
        </div>
        <div class="years">
          {#each years as y (y.path)}
            {@const kids = childrenOf(y.path)}
            <div class="year">
              <div class="row">
                <label class:dim={covered(s, y.path)}>
                  <input type="checkbox" checked={has(s, y.path) || covered(s, y.path)} disabled={covered(s, y.path)} onchange={() => toggle(r, y.path)} />
                  <b>{y.path}</b>
                </label>
                <span class="count">{y.count.toLocaleString()} · {formatBytes(y.bytes)}</span>
                {#if kids.length}
                  <button class="more" class:open={open[r.id + y.path]} onclick={() => (open[r.id + y.path] = !open[r.id + y.path])} aria-label="Show folders">
                    <svg viewBox="0 0 24 24"><path d="m9 6 6 6-6 6" /></svg>
                  </button>
                {/if}
              </div>
              {#if open[r.id + y.path]}
                <div class="kids" transition:slide={{ duration: 220 }}>
                  {#each kids as k (k.path)}
                    <label class="row kid" class:dim={covered(s, k.path)}>
                      <input type="checkbox" checked={has(s, k.path) || covered(s, k.path)} disabled={covered(s, k.path)} onchange={() => toggle(r, k.path)} />
                      {k.path.slice(y.path.length + 1)}
                      <span class="count">{k.count.toLocaleString()}</span>
                    </label>
                  {/each}
                </div>
              {/if}
            </div>
          {/each}
        </div>
      </div>
    </section>
  {/each}
</div>

{#if hintRow}
  {@const folder = setFor(hintRow).folder ?? hintRow.defaultFolder}
  <div class="veil" transition:fade={{ duration: 180 }} onclick={() => (hintFor = null)} role="presentation"></div>
  <div class="modal" role="dialog" aria-modal="true" aria-label="Sync with Apple Devices" transition:scale={{ start: 0.94, duration: 260 }}>
    <h2>Sync the folder to your iPhone</h2>
    {#if hintSend?.state === 'sending'}
      <p class="line">Filling the folder: {hintSend.done.toLocaleString()} of {hintSend.total.toLocaleString()}…</p>
      <div class="bar wide"><div style="transform: scaleX({hintSend.total ? hintSend.done / hintSend.total : 0})"></div></div>
    {:else if hintSend?.state === 'done'}
      <p class="line ok">{hintSend.message}. Apple Devices is opening.</p>
    {:else if hintSend?.state === 'error'}
      <p class="line bad">{hintSend.message}</p>
    {/if}
    <p class="sub">Set this up once. After that, each "Send to iPhone" only needs <b>Sync</b> in Apple Devices.</p>
    <ol>
      <li>On the iPhone, turn <b>iCloud Photos off</b> (Settings › Photos). Apple only syncs photos from a PC when it's off.</li>
      <li>In <b>Apple Devices</b>, click your iPhone in the sidebar, then <b>Photos</b>.</li>
      <li>Tick <b>Sync photos to your device from</b>, choose <b>Choose folder…</b> and pick:
        <div class="path"><code>{folder}</code><button class="btn" onclick={() => copy(folder)}>Copy</button></div>
      </li>
      <li>Choose <b>All folders</b> (and <b>Include videos</b>), then <b>Apply</b> or <b>Sync</b>.</li>
    </ol>
    <p class="sub">The photos appear on the iPhone as a synced album next to your camera roll. Foto never takes anything out of the folder, so nothing synced disappears.</p>
    <div class="modal-actions">
      <button class="btn" onclick={openApple}>Open Apple Devices</button>
      <button class="btn primary" onclick={() => (hintFor = null)}>Got it</button>
    </div>
  </div>
{/if}

<style>
  .page {
    padding: 26px 34px 60px;
    max-width: 1180px;
  }
  h1 {
    margin: 0;
    font-size: 2rem;
    letter-spacing: -0.04em;
  }
  h2 {
    margin: 0 0 8px;
    font-size: 1.15rem;
  }
  h3 {
    margin: 0;
    font-size: 0.95rem;
  }
  .lead {
    color: var(--muted);
    margin: 6px 0 26px;
  }
  .card {
    background: var(--panel);
    border: 1px solid var(--line);
    border-radius: 20px;
    padding: 24px;
    margin-bottom: 18px;
  }
  .card.bad {
    color: var(--warn);
  }
  .empty {
    color: var(--muted);
    line-height: 1.6;
  }
  .empty ul {
    padding-left: 1.1em;
    margin: 6px 0 0;
  }
  .empty b {
    color: var(--text);
  }
  .top {
    display: flex;
    gap: 16px;
    align-items: center;
  }
  .icon {
    width: 46px;
    height: 46px;
    border-radius: 14px;
    display: grid;
    place-items: center;
    background: linear-gradient(135deg, rgba(255, 122, 89, 0.18), rgba(124, 92, 255, 0.18));
    flex: none;
  }
  .icon svg,
  .more svg {
    width: 24px;
    height: 24px;
    fill: none;
    stroke: var(--text);
    stroke-width: 1.7;
    stroke-linecap: round;
    stroke-linejoin: round;
  }
  .icon.busy {
    animation: glow 1.6s ease-in-out infinite;
  }
  @keyframes glow {
    50% {
      box-shadow: 0 0 0 6px rgba(255, 61, 129, 0.15), 0 0 24px rgba(255, 61, 129, 0.45);
    }
  }
  .info {
    flex: 1;
    min-width: 0;
  }
  .name {
    font-weight: 600;
  }
  .state {
    font-weight: 400;
    font-size: 0.75rem;
    color: var(--faint);
    margin-left: 8px;
  }
  .state.on {
    color: var(--ok);
  }
  .line {
    color: var(--muted);
    font-size: 0.86rem;
    margin-top: 3px;
  }
  .line b {
    color: var(--text);
  }
  .line.ok {
    color: var(--ok);
  }
  .line.bad {
    color: var(--warn);
  }
  .bar {
    height: 5px;
    border-radius: 9px;
    background: rgba(255, 255, 255, 0.07);
    overflow: hidden;
    margin-top: 8px;
    max-width: 360px;
  }
  .bar.wide {
    max-width: none;
    margin-bottom: 14px;
  }
  .bar div {
    height: 100%;
    background: var(--grad);
    transform-origin: left;
    transition: transform 0.4s var(--ease);
  }
  .how {
    display: flex;
    flex-wrap: wrap;
    gap: 10px 22px;
    align-items: center;
    margin: 18px 0 0;
    font-size: 0.86rem;
    color: var(--muted);
  }
  .how label {
    display: flex;
    gap: 8px;
    align-items: center;
    cursor: pointer;
  }
  input[type='radio'],
  input[type='checkbox'] {
    accent-color: var(--accent);
  }
  .pill-note {
    background: var(--grad);
    color: white;
    border-radius: 99px;
    padding: 4px 12px;
    font-size: 0.78rem;
    font-weight: 600;
  }
  .sub {
    color: var(--faint);
    font-size: 0.83rem;
  }
  .folder {
    display: flex;
    gap: 10px;
    align-items: center;
    margin-top: 12px;
  }
  .folder input {
    flex: 1;
    background: rgba(255, 255, 255, 0.04);
    border: 1px solid var(--line);
    border-radius: 10px;
    padding: 8px 12px;
    color: var(--text);
    font: inherit;
    font-size: 0.85rem;
  }
  code {
    font-size: 0.82rem;
    color: var(--text);
    word-break: break-all;
  }
  .pick {
    margin-top: 20px;
    border-top: 1px solid var(--line);
    padding-top: 16px;
  }
  .pick-head {
    display: flex;
    align-items: center;
    justify-content: space-between;
    margin-bottom: 10px;
  }
  .all {
    display: flex;
    gap: 8px;
    align-items: center;
    font-size: 0.86rem;
    cursor: pointer;
  }
  .years {
    display: grid;
    grid-template-columns: repeat(auto-fill, minmax(250px, 1fr));
    gap: 6px 18px;
  }
  .row {
    display: flex;
    align-items: center;
    gap: 8px;
    padding: 5px 0;
    font-size: 0.88rem;
  }
  .row label {
    display: flex;
    gap: 8px;
    align-items: center;
    cursor: pointer;
  }
  .dim {
    opacity: 0.6;
  }
  .count {
    margin-left: auto;
    color: var(--faint);
    font-size: 0.78rem;
  }
  .more {
    background: none;
    border: none;
    padding: 2px;
    cursor: pointer;
    display: grid;
  }
  .more svg {
    width: 16px;
    height: 16px;
    transition: transform 0.25s var(--ease);
  }
  .more.open svg {
    transform: rotate(90deg);
  }
  .kids {
    padding-left: 24px;
  }
  .kid {
    cursor: pointer;
    color: var(--muted);
  }
  .veil {
    position: fixed;
    inset: 0;
    background: rgba(5, 6, 12, 0.6);
    backdrop-filter: blur(6px);
    z-index: 40;
  }
  .modal {
    position: fixed;
    left: 50%;
    top: 50%;
    translate: -50% -50%;
    width: min(620px, calc(100vw - 40px));
    max-height: calc(100vh - 60px);
    overflow: auto;
    background: var(--panel);
    border: 1px solid var(--line);
    border-radius: 22px;
    padding: 28px;
    z-index: 41;
    box-shadow: 0 30px 80px -20px rgba(0, 0, 0, 0.7);
  }
  ol {
    padding-left: 1.2em;
    line-height: 1.6;
    color: var(--muted);
    font-size: 0.9rem;
  }
  ol b {
    color: var(--text);
  }
  ol li {
    margin-bottom: 8px;
  }
  .path {
    display: flex;
    gap: 10px;
    align-items: center;
    margin-top: 6px;
    background: rgba(255, 255, 255, 0.04);
    border-radius: 10px;
    padding: 8px 10px;
  }
  .path code {
    flex: 1;
  }
  .modal-actions {
    display: flex;
    justify-content: flex-end;
    gap: 10px;
    margin-top: 18px;
  }
</style>
