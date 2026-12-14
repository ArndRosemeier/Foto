<script lang="ts">
  import { fly, fade, scale } from 'svelte/transition';
  import { flip } from 'svelte/animate';
  import { store } from './store.svelte';
  import { api } from '../lib/api';
  import { formatBytes } from '../lib/media';
  import Cable from './Cable.svelte';
  import Bluetooth from './Bluetooth.svelte';

  let folder = $state('');
  let busy = $state(false);
  let urlIndex = $state(0);
  let now = $state(Date.now());
  $effect(() => {
    const t = setInterval(() => (now = Date.now()), 2000);
    return () => clearInterval(t);
  });

  const urls = $derived(store.app?.phone.urls ?? []);
  const livePhones = $derived(Object.entries(store.phones).filter(([, t]) => now - t < 60_000).map(([d]) => d));
  const sending = $derived(store.transfers.filter((t) => t.state === 'sending'));
  const recent = $derived(store.transfers.filter((t) => t.state !== 'sending').slice(0, 60));
  const counts = $derived({
    done: store.transfers.filter((t) => t.state === 'done').length,
    dup: store.transfers.filter((t) => t.state === 'duplicate').length + store.skipped,
    failed: store.transfers.filter((t) => t.state === 'failed').length,
  });

  async function browse() {
    try {
      const r = await api.pickFolder();
      if (r.path) folder = r.path;
    } catch (e) {
      store.toast('bad', (e as Error).message);
    }
  }

  const folderTask = $derived(store.task?.kind === 'import' ? store.task : null);

  async function importFolder() {
    if (!folder.trim()) return;
    busy = true;
    store.lastImport = null;
    try {
      await api.importFolder(folder.trim());
      store.toast('info', 'Import started');
    } catch (e) {
      store.toast('bad', (e as Error).message);
    }
    busy = false;
  }

  async function resetPairing() {
    await api.resetPairing();
    await store.refresh();
    store.toast('ok', 'New pairing code made. Old phone links no longer work.');
  }
</script>

<div class="page">
  <h1>Import</h1>
  <p class="lead">Photos and videos arrive verified, land in your folder layout, and anything already in the library is skipped.</p>

  <div class="cols">
    <section class="card phone" in:fly={{ y: 20, duration: 500 }}>
      <div class="qr-wrap">
        <div class="glow"></div>
        {#if store.app}
          {#key store.app.phone.qr}
            <div class="qr" in:scale={{ start: 0.85, duration: 500 }}>{@html store.app.phone.qr}</div>
          {/key}
        {/if}
      </div>
      <div class="phone-text">
        <h2>From your phone</h2>
        <ol>
          <li>Connect the phone to the same Wi-Fi as this computer.</li>
          <li>Point its camera at the code and open the link.</li>
          <li>Choose photos and videos. Select all is fine: what's already here is skipped.</li>
        </ol>
        {#if urls.length}
          <div class="url">
            <code>{urls[urlIndex]?.replace(/#.*/, '')}</code>
            {#if urls.length > 1}
              <button class="link" onclick={() => (urlIndex = (urlIndex + 1) % urls.length)}>Other network</button>
            {/if}
          </div>
        {/if}
        <div class="phones">
          {#each livePhones as p (p)}
            <span class="phone-chip" in:scale={{ start: 0.7, duration: 400 }}><i></i>{p}</span>
          {:else}
            <span class="waiting">Waiting for a phone…</span>
          {/each}
        </div>
        <button class="link small" onclick={resetPairing}>Make a new pairing code</button>
      </div>
    </section>

    <section class="card folder" in:fly={{ y: 20, duration: 500, delay: 80 }}>
      <h2>From a folder</h2>
      <p class="muted">Bring in another collection, an old backup, a camera card. Every sub-folder is included, photos the library already has are skipped, and the originals stay where they are.</p>
      <form onsubmit={(e) => { e.preventDefault(); importFolder(); }}>
        <input class="field" placeholder="D:\Old photos" bind:value={folder} />
        <button type="button" class="btn" onclick={browse}>Browse…</button>
        <button class="btn primary" disabled={busy || !!folderTask || !folder.trim()}>Import</button>
      </form>
      {#if folderTask}
        <div class="fprog" transition:fade>
          <div class="fline">{folderTask.done.toLocaleString()}{folderTask.total ? ` of ${folderTask.total.toLocaleString()}` : ''} · <span class="muted">{folderTask.label}</span></div>
          <div class="fbar"><div style="transform: scaleX({folderTask.total ? folderTask.done / folderTask.total : 0})"></div></div>
        </div>
      {:else if store.lastImport}
        <div class="fdone" in:fade>{store.lastImport}</div>
      {/if}
    </section>
  </div>

  <div class="cols second">
    <div in:fly={{ y: 20, duration: 500, delay: 120 }}><Cable /></div>
    <div in:fly={{ y: 20, duration: 500, delay: 180 }}><Bluetooth /></div>
  </div>

  {#if store.transfers.length || store.skipped}
    <section class="transfers" in:fade>
      <div class="t-head">
        <h2>Transfers</h2>
        <div class="tally">
          <span class="ok">{counts.done} saved</span>
          <span>{counts.dup} already there</span>
          {#if counts.failed}<span class="bad">{counts.failed} failed</span>{/if}
        </div>
      </div>
      {#each sending as t (t.id)}
        <div class="t live" animate:flip={{ duration: 300 }} in:fly={{ y: -12, duration: 300 }}>
          <div class="t-name">{t.name}<span>{t.device}</span></div>
          <div class="bar"><div style="transform: scaleX({t.size ? t.received / t.size : 0})"></div></div>
          <div class="t-size">{formatBytes(t.received)} / {formatBytes(t.size)}</div>
        </div>
      {/each}
      {#each recent as t (t.id)}
        <div class="t" animate:flip={{ duration: 300 }} in:fly={{ y: -12, duration: 300 }}>
          <div class="t-name">{t.name}<span>{t.device}{t.note ? ` · ${t.note}` : ''}</span></div>
          <span class="badge {t.state}">{t.state === 'done' ? 'Saved' : t.state === 'duplicate' ? 'Already there' : 'Failed'}</span>
        </div>
      {/each}
    </section>
  {/if}
</div>

<style>
  .fprog {
    margin-top: 14px;
  }
  .fline {
    font-size: 0.85rem;
    white-space: nowrap;
    overflow: hidden;
    text-overflow: ellipsis;
  }
  .fbar {
    height: 5px;
    border-radius: 9px;
    background: rgba(255, 255, 255, 0.07);
    overflow: hidden;
    margin-top: 8px;
  }
  .fbar div {
    height: 100%;
    background: var(--grad);
    transform-origin: left;
    transition: transform 0.4s var(--ease);
  }
  .fdone {
    margin-top: 14px;
    font-size: 0.86rem;
    color: var(--ok);
  }
  .page {
    padding: 26px 34px 60px;
    max-width: 1180px;
  }
  h1 {
    margin: 0;
    font-size: 2rem;
    letter-spacing: -0.04em;
  }
  .lead {
    color: var(--muted);
    margin: 6px 0 26px;
  }
  h2 {
    margin: 0 0 10px;
    font-size: 1.15rem;
    letter-spacing: -0.02em;
  }
  .cols {
    display: grid;
    grid-template-columns: 1.6fr 1fr;
    gap: 18px;
  }
  .second {
    margin-top: 18px;
    grid-template-columns: 1.6fr 1fr;
    align-items: start;
  }
  .card {
    background: var(--panel);
    border: 1px solid var(--line);
    border-radius: 20px;
    padding: 24px;
  }
  .phone {
    display: flex;
    gap: 28px;
    align-items: center;
  }
  .qr-wrap {
    position: relative;
    flex: none;
  }
  .glow {
    position: absolute;
    inset: -18px;
    border-radius: 34px;
    background: var(--grad);
    filter: blur(28px);
    opacity: 0.45;
    animation: breathe 4s ease-in-out infinite;
  }
  @keyframes breathe {
    50% {
      opacity: 0.75;
      transform: scale(1.04);
      filter: blur(34px) hue-rotate(25deg);
    }
  }
  .qr {
    position: relative;
    background: white;
    padding: 14px;
    border-radius: 20px;
    line-height: 0;
  }
  .qr :global(svg) {
    width: 230px;
    height: 230px;
  }
  ol {
    color: var(--muted);
    padding-left: 1.2em;
    line-height: 1.6;
    margin: 0 0 14px;
  }
  .url {
    display: flex;
    gap: 10px;
    align-items: center;
    margin-bottom: 14px;
  }
  code {
    font-family: ui-monospace, 'Cascadia Code', monospace;
    font-size: 0.85rem;
    background: rgba(0, 0, 0, 0.35);
    padding: 6px 10px;
    border-radius: 8px;
  }
  .phones {
    display: flex;
    flex-wrap: wrap;
    gap: 8px;
    min-height: 30px;
    align-items: center;
  }
  .phone-chip {
    display: inline-flex;
    gap: 8px;
    align-items: center;
    background: rgba(61, 220, 151, 0.1);
    color: var(--ok);
    border-radius: 99px;
    padding: 5px 12px;
    font-size: 0.85rem;
    font-weight: 560;
  }
  .phone-chip i {
    width: 8px;
    height: 8px;
    border-radius: 50%;
    background: var(--ok);
    animation: pulse-ring 1.8s infinite;
  }
  .waiting {
    color: var(--faint);
    font-size: 0.85rem;
    animation: blink 2.4s ease-in-out infinite;
  }
  @keyframes blink {
    50% {
      opacity: 0.4;
    }
  }
  .link {
    background: none;
    border: none;
    color: var(--accent);
    padding: 0;
    font-size: 0.85rem;
  }
  .small {
    margin-top: 12px;
    color: var(--faint);
    font-size: 0.78rem;
  }
  .muted {
    color: var(--muted);
    line-height: 1.5;
  }
  form {
    display: flex;
    flex-wrap: wrap;
    gap: 10px;
    margin-top: 16px;
  }
  form .field {
    flex: 1 0 100%;
    min-width: 0;
  }
  form .btn {
    flex: 1;
  }
  .transfers {
    margin-top: 22px;
    background: var(--panel);
    border: 1px solid var(--line);
    border-radius: 20px;
    padding: 18px 20px;
  }
  .t-head {
    display: flex;
    justify-content: space-between;
    align-items: baseline;
  }
  .tally {
    display: flex;
    gap: 14px;
    font-size: 0.85rem;
    color: var(--muted);
  }
  .tally .ok {
    color: var(--ok);
  }
  .tally .bad {
    color: var(--bad);
  }
  .t {
    display: flex;
    align-items: center;
    gap: 16px;
    padding: 11px 0;
    border-top: 1px solid var(--line);
  }
  .t-name {
    flex: 1;
    min-width: 0;
    white-space: nowrap;
    overflow: hidden;
    text-overflow: ellipsis;
  }
  .t-name span {
    color: var(--faint);
    font-size: 0.8rem;
    margin-left: 10px;
  }
  .bar {
    width: 240px;
    height: 6px;
    background: rgba(255, 255, 255, 0.07);
    border-radius: 9px;
    overflow: hidden;
  }
  .bar div {
    height: 100%;
    background: var(--grad);
    transform-origin: left;
    transition: transform 0.4s var(--ease);
    box-shadow: 0 0 12px rgba(255, 61, 129, 0.7);
  }
  .t-size {
    width: 150px;
    text-align: right;
    font-size: 0.8rem;
    color: var(--muted);
    font-variant-numeric: tabular-nums;
  }
  .badge {
    font-size: 0.75rem;
    padding: 4px 10px;
    border-radius: 99px;
    font-weight: 600;
  }
  .badge.done {
    color: var(--ok);
    background: rgba(61, 220, 151, 0.12);
  }
  .badge.duplicate {
    color: var(--muted);
    background: var(--panel-2);
  }
  .badge.failed {
    color: var(--bad);
    background: rgba(255, 92, 108, 0.12);
  }
  @media (max-width: 1100px) {
    .cols {
      grid-template-columns: 1fr;
    }
  }
</style>
