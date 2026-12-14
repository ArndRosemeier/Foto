<script lang="ts">
  import { onMount } from 'svelte';
  import { slide } from 'svelte/transition';
  import { store } from './store.svelte';
  import { api, type WatchFolder } from '../lib/api';

  let folders = $state<WatchFolder[]>([]);
  let here = $state(true);
  let adding = $state(false);
  let newPath = $state('');
  let newTake = $state(false);
  const inbox = $derived(folders.find((f) => f.label === 'Bluetooth'));

  onMount(async () => {
    const w = await api.watchFolders();
    folders = w.folders;
    here = w.bluetooth_here;
  });

  async function receive() {
    try {
      await api.bluetoothReceive();
      store.toast('info', 'Windows is waiting for your phone');
    } catch (e) {
      store.toast('bad', (e as Error).message);
    }
  }

  async function save(next: WatchFolder[]) {
    try {
      await api.setWatchFolders(next);
      folders = next;
      return true;
    } catch (e) {
      store.toast('bad', (e as Error).message);
      return false;
    }
  }

  async function add() {
    const path = newPath.trim();
    if (!path) return;
    const label = path.split(/[\\/]/).filter(Boolean).pop() ?? 'Folder';
    if (await save([...folders, { path, label, take: newTake }])) {
      adding = false;
      newPath = '';
    }
  }

  function copy(text: string) {
    navigator.clipboard?.writeText(text);
    store.toast('ok', 'Folder path copied');
  }
</script>

<section class="card">
  <div class="head">
    <h2>Bluetooth</h2>
    <span class="sub">Android phones</span>
  </div>
  <ol>
    <li>Pair the phone with this computer once (Windows Settings › Bluetooth).</li>
    <li>Click <b>Receive</b>; Windows opens its receive window.</li>
    <li>On the phone, select photos › Share › Bluetooth › this computer.</li>
    <li>When Windows asks where to save, choose the inbox below. Foto takes them in from there.</li>
  </ol>
  {#if inbox}
    <button class="path" onclick={() => copy(inbox.path)} title="Copy">
      <code>{inbox.path}</code><span>Copy</span>
    </button>
  {/if}
  <div class="row">
    <button class="btn primary" onclick={receive} disabled={!here}>Receive</button>
    <span class="note">Slow (about a photo a second): best for a few pictures.</span>
  </div>

  <div class="watch">
    <h3>Watched folders</h3>
    {#each folders as f, i (f.path)}
      <div class="wf" transition:slide>
        <code>{f.path}</code>
        <span class="tag">{f.take ? 'inbox: originals removed' : 'originals kept'}</span>
        <button class="x" onclick={() => save(folders.filter((_, j) => j !== i))} aria-label="Stop watching">✕</button>
      </div>
    {/each}
    {#if adding}
      <form transition:slide onsubmit={(e) => { e.preventDefault(); add(); }}>
        <input class="field" placeholder="C:\Users\you\Downloads" bind:value={newPath} />
        <label><input type="checkbox" bind:checked={newTake} /> remove originals</label>
        <button class="btn">Watch</button>
      </form>
    {:else}
      <button class="link" onclick={() => (adding = true)}>+ Watch another folder (a Downloads or sync folder)</button>
    {/if}
  </div>
</section>

<style>
  .card {
    background: var(--panel);
    border: 1px solid var(--line);
    border-radius: 20px;
    padding: 24px;
  }
  .head {
    display: flex;
    align-items: baseline;
    gap: 12px;
  }
  h2 {
    margin: 0;
    font-size: 1.15rem;
    letter-spacing: -0.02em;
  }
  h3 {
    margin: 0 0 8px;
    font-size: 0.8rem;
    text-transform: uppercase;
    letter-spacing: 0.08em;
    color: var(--faint);
    font-weight: 600;
  }
  .sub {
    color: var(--faint);
    font-size: 0.85rem;
  }
  ol {
    color: var(--muted);
    font-size: 0.88rem;
    line-height: 1.6;
    padding-left: 1.2em;
    margin: 12px 0;
  }
  ol b {
    color: var(--text);
  }
  .path {
    display: flex;
    width: 100%;
    gap: 10px;
    align-items: center;
    justify-content: space-between;
    background: rgba(0, 0, 0, 0.3);
    border: 1px dashed rgba(255, 255, 255, 0.14);
    border-radius: 10px;
    padding: 8px 12px;
    text-align: left;
    transition: border-color 0.2s;
  }
  .path:hover {
    border-color: var(--accent);
  }
  .path span {
    font-size: 0.75rem;
    color: var(--accent);
  }
  code {
    font-family: ui-monospace, 'Cascadia Code', monospace;
    font-size: 0.8rem;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }
  .row {
    display: flex;
    gap: 12px;
    align-items: center;
    margin-top: 14px;
  }
  .note {
    color: var(--faint);
    font-size: 0.8rem;
  }
  .watch {
    margin-top: 20px;
    padding-top: 16px;
    border-top: 1px solid var(--line);
  }
  .wf {
    display: flex;
    gap: 10px;
    align-items: center;
    padding: 5px 0;
  }
  .wf code {
    flex: 1;
    color: var(--muted);
  }
  .tag {
    font-size: 0.72rem;
    color: var(--faint);
    white-space: nowrap;
  }
  .x {
    background: none;
    border: none;
    color: var(--faint);
  }
  .x:hover {
    color: var(--bad);
  }
  form {
    display: flex;
    gap: 10px;
    align-items: center;
    margin-top: 6px;
  }
  form label {
    font-size: 0.8rem;
    color: var(--muted);
    white-space: nowrap;
  }
  .link {
    background: none;
    border: none;
    color: var(--accent);
    padding: 4px 0;
    font-size: 0.85rem;
  }
</style>
