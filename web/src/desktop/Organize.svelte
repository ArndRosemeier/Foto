<script lang="ts">
  import { fly, fade, slide } from 'svelte/transition';
  import { store } from './store.svelte';
  import { api, type Layout } from '../lib/api';

  const presets: { name: string; layout: Layout }[] = [
    { name: 'Year / Month', layout: { folder: '{year}/{year}-{month} {month_name}', file: '{name}' } },
    { name: 'Year / Date', layout: { folder: '{year}/{date}', file: '{name}' } },
    { name: 'By camera', layout: { folder: '{camera}/{year}', file: '{date} {time}' } },
    { name: 'Photos and videos apart', layout: { folder: '{kind}/{year}/{month} {month_name}', file: '{name}' } },
    { name: 'By phone', layout: { folder: '{source}/{year}-{month}', file: '{name}' } },
  ];

  let folder = $state(store.app?.layout.folder ?? '');
  let file = $state(store.app?.layout.file ?? '');
  let focused = $state<'folder' | 'file'>('folder');
  let preview = $state<{ error?: string; moves?: number; samples?: { id: number; from: string; to: string }[] } | null>(null);
  let confirming = $state(false);
  let libPath = $state(store.app?.library ?? '');
  let scanReport = $state<Awaited<ReturnType<typeof api.scan>> | null>(null);
  let scanning = $state(false);

  $effect(() => {
    if (store.app && !folder && !file) {
      folder = store.app.layout.folder;
      file = store.app.layout.file;
      libPath = store.app.library;
    }
  });

  // Live preview, a moment after typing stops.
  $effect(() => {
    const l = { folder, file };
    if (!l.file) return;
    const t = setTimeout(async () => {
      try {
        preview = await api.preview(l);
      } catch (e) {
        preview = { error: (e as Error).message };
      }
    }, 250);
    return () => clearTimeout(t);
  });

  const changed = $derived(store.app && (store.app.layout.folder !== folder || store.app.layout.file !== file));
  const example = $derived(store.items[0]);

  function insert(tok: string) {
    if (focused === 'folder') folder += (folder && !folder.endsWith('/') && !folder.endsWith(' ') ? ' ' : '') + `{${tok}}`;
    else file += (file && !file.endsWith(' ') ? ' ' : '') + `{${tok}}`;
  }

  async function saveOnly() {
    try {
      await api.setLayout({ folder, file });
      await store.refresh();
      store.toast('ok', 'New imports will use this layout');
    } catch (e) {
      store.toast('bad', (e as Error).message);
    }
  }

  async function applyAll() {
    confirming = false;
    try {
      await api.reorganize({ folder, file });
      store.toast('info', 'Reorganizing your library…');
    } catch (e) {
      store.toast('bad', (e as Error).message);
    }
  }

  async function switchLib() {
    try {
      await api.switchLibrary(libPath.trim());
      await store.refresh();
      folder = store.app!.layout.folder;
      file = store.app!.layout.file;
      store.toast('ok', 'Library opened');
    } catch (e) {
      store.toast('bad', (e as Error).message);
    }
  }

  async function scan() {
    scanning = true;
    try {
      scanReport = await api.scan();
    } catch (e) {
      store.toast('bad', (e as Error).message);
    }
    scanning = false;
  }
</script>

<div class="page">
  <h1>Organize</h1>
  <p class="lead">Decide how your library folder is laid out. Foto keeps every file where this says, and never stores the same photo twice.</p>

  <section class="card" in:fly={{ y: 20, duration: 500 }}>
    <div class="presets">
      {#each presets as p}
        <button
          class="preset"
          class:on={p.layout.folder === folder && p.layout.file === file}
          onclick={() => {
            folder = p.layout.folder;
            file = p.layout.file;
          }}>{p.name}</button
        >
      {/each}
    </div>

    <div class="editor">
      <label>
        <span>Folders</span>
        <input class="field mono" bind:value={folder} onfocus={() => (focused = 'folder')} spellcheck="false" />
      </label>
      <div class="slash">/</div>
      <label class="file">
        <span>File name</span>
        <input class="field mono" bind:value={file} onfocus={() => (focused = 'file')} spellcheck="false" />
      </label>
    </div>

    <div class="tokens">
      {#each store.app?.tokens ?? [] as t}
        <button class="token" title={t.about} onclick={() => insert(t.name)}>{`{${t.name}}`}</button>
      {/each}
    </div>

    {#if preview?.error}
      <div class="error" transition:slide>{preview.error}</div>
    {:else if example && preview}
      <div class="preview" transition:slide>
        <div class="p-head">
          {#if preview.moves}
            <b>{preview.moves.toLocaleString()}</b> of {store.items.length.toLocaleString()} files would move
          {:else}
            Every file already sits where this layout puts it
          {/if}
        </div>
        {#each preview.samples ?? [] as s (s.id)}
          <div class="move" in:fade>
            <span class="from">{s.from}</span>
            <span class="arrow">→</span>
            <span class="to">{s.to}</span>
          </div>
        {/each}
      </div>
    {/if}

    <div class="actions">
      <button class="btn" disabled={!changed || !!preview?.error} onclick={saveOnly}>Use for new imports only</button>
      <button class="btn primary" disabled={!preview?.moves || !!preview?.error || !!store.task} onclick={() => (confirming = true)}>Apply to the whole library</button>
    </div>
    {#if confirming}
      <div class="confirm" transition:slide>
        <p>Move {preview?.moves?.toLocaleString()} files into this layout? Each move is journaled, so it finishes safely even if the computer turns off midway.</p>
        <button class="btn" onclick={() => (confirming = false)}>Cancel</button>
        <button class="btn primary" onclick={applyAll}>Move files</button>
      </div>
    {/if}
  </section>

  <div class="cols">
    <section class="card" in:fly={{ y: 20, duration: 500, delay: 80 }}>
      <h2>Library folder</h2>
      <p class="muted">Where your photos live. Pointing Foto at another folder opens (or starts) a library there.</p>
      <form onsubmit={(e) => { e.preventDefault(); switchLib(); }}>
        <input class="field mono" bind:value={libPath} />
        <button class="btn" disabled={!libPath.trim() || libPath === store.app?.library}>Open</button>
      </form>
    </section>
    <section class="card" in:fly={{ y: 20, duration: 500, delay: 140 }}>
      <h2>Check the folder</h2>
      <p class="muted">Finds files you put into the library folder yourself, follows files you moved, and lists duplicates among them.</p>
      <button class="btn" onclick={scan} disabled={scanning}>{scanning ? 'Checking…' : 'Check now'}</button>
      {#if scanReport}
        <div class="report" transition:slide>
          <div><b>{scanReport.indexed}</b> new files added to the catalog</div>
          <div><b>{scanReport.already_known}</b> already known</div>
          {#if scanReport.missing}<div class="warn"><b>{scanReport.missing}</b> missing from disk</div>{/if}
          {#if scanReport.duplicates.length}
            <div class="warn"><b>{scanReport.duplicates.length}</b> duplicates found (left alone, not catalogued):</div>
            {#each scanReport.duplicates.slice(0, 20) as d}
              <div class="dup mono">{d.path} <span>= {d.same_as}</span></div>
            {/each}
          {/if}
        </div>
      {/if}
    </section>
  </div>
</div>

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
    font-size: 1.1rem;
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
  }
  .presets {
    display: flex;
    flex-wrap: wrap;
    gap: 8px;
    margin-bottom: 20px;
  }
  .preset {
    border: 1px solid var(--line);
    background: transparent;
    border-radius: 99px;
    padding: 7px 14px;
    color: var(--muted);
    font-size: 0.85rem;
    transition: all 0.25s var(--ease);
  }
  .preset:hover {
    color: var(--text);
    border-color: rgba(255, 255, 255, 0.2);
  }
  .preset.on {
    background: var(--grad);
    color: white;
    border-color: transparent;
    box-shadow: 0 6px 20px -8px rgba(255, 61, 129, 0.8);
  }
  .editor {
    display: flex;
    align-items: flex-end;
    gap: 10px;
  }
  .editor label {
    flex: 2;
    display: flex;
    flex-direction: column;
    gap: 6px;
  }
  .editor label.file {
    flex: 1;
  }
  .editor span {
    font-size: 0.75rem;
    color: var(--faint);
    text-transform: uppercase;
    letter-spacing: 0.08em;
  }
  .slash {
    color: var(--faint);
    font-size: 1.4rem;
    padding-bottom: 8px;
  }
  .mono {
    font-family: ui-monospace, 'Cascadia Code', monospace;
    font-size: 0.88rem;
  }
  .tokens {
    display: flex;
    flex-wrap: wrap;
    gap: 6px;
    margin: 14px 0 18px;
  }
  .token {
    font-family: ui-monospace, 'Cascadia Code', monospace;
    font-size: 0.78rem;
    border: 1px dashed rgba(255, 255, 255, 0.14);
    background: rgba(255, 255, 255, 0.03);
    border-radius: 8px;
    padding: 5px 9px;
    color: var(--muted);
    transition: transform 0.25s var(--spring), color 0.2s, border-color 0.2s;
  }
  .token:hover {
    color: var(--text);
    border-color: var(--accent);
    transform: translateY(-2px);
  }
  .preview {
    background: rgba(0, 0, 0, 0.25);
    border: 1px solid var(--line);
    border-radius: 14px;
    padding: 14px 16px;
    margin-bottom: 18px;
  }
  .p-head {
    color: var(--muted);
    font-size: 0.88rem;
    margin-bottom: 8px;
  }
  .p-head b {
    color: var(--text);
  }
  .move {
    display: flex;
    gap: 10px;
    font-family: ui-monospace, 'Cascadia Code', monospace;
    font-size: 0.8rem;
    padding: 4px 0;
    min-width: 0;
  }
  .from {
    color: var(--faint);
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
    flex: 1;
  }
  .arrow {
    color: var(--accent);
  }
  .to {
    color: var(--text);
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
    flex: 1;
  }
  .error {
    color: var(--bad);
    background: rgba(255, 92, 108, 0.1);
    border-radius: 12px;
    padding: 10px 14px;
    margin-bottom: 18px;
    font-size: 0.88rem;
  }
  .actions {
    display: flex;
    gap: 10px;
    justify-content: flex-end;
  }
  .confirm {
    margin-top: 14px;
    padding: 14px 16px;
    border-radius: 14px;
    background: rgba(255, 181, 71, 0.08);
    border: 1px solid rgba(255, 181, 71, 0.25);
    display: flex;
    gap: 10px;
    align-items: center;
  }
  .confirm p {
    flex: 1;
    margin: 0;
    font-size: 0.88rem;
    color: var(--muted);
  }
  .cols {
    display: grid;
    grid-template-columns: 1fr 1fr;
    gap: 18px;
    margin-top: 18px;
  }
  .muted {
    color: var(--muted);
    line-height: 1.5;
    font-size: 0.9rem;
  }
  form {
    display: flex;
    gap: 10px;
  }
  .report {
    margin-top: 14px;
    font-size: 0.88rem;
    color: var(--muted);
    line-height: 1.7;
  }
  .report b {
    color: var(--text);
  }
  .warn b {
    color: var(--warn);
  }
  .dup {
    font-size: 0.75rem;
    color: var(--faint);
  }
  .dup span {
    color: var(--muted);
  }
</style>
