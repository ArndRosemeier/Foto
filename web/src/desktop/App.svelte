<script lang="ts">
  import { onMount } from 'svelte';
  import { fly, fade } from 'svelte/transition';
  import { store } from './store.svelte';
  import Library from './Library.svelte';
  import Import from './Import.svelte';
  import Organize from './Organize.svelte';
  import Phones from './Phones.svelte';
  import Toasts from './Toasts.svelte';
  import { formatBytes } from '../lib/media';

  type View = 'library' | 'import' | 'phones' | 'organize';
  let view = $state<View>((location.hash.slice(1) as View) || 'library');
  $effect(() => {
    history.replaceState(null, '', `#${view}`);
  });

  onMount(() => store.start());

  const sending = $derived(store.transfers.filter((t) => t.state === 'sending').length);
  const nav: { id: View; label: string; icon: string }[] = [
    { id: 'library', label: 'Library', icon: 'M4 5h16v14H4zM4 15l5-5 4 4 3-3 4 4' },
    { id: 'import', label: 'Import', icon: 'M12 3v12m0 0-4-4m4 4 4-4M5 21h14' },
    { id: 'phones', label: 'To phone', icon: 'M8 2h8a2 2 0 0 1 2 2v16a2 2 0 0 1-2 2H8a2 2 0 0 1-2-2V4a2 2 0 0 1 2-2zM12 7v7m0 0-3-3m3 3 3-3M11 18h2' },
    { id: 'organize', label: 'Organize', icon: 'M3 7h7l2 2h9v10H3zM3 7V5h6' },
  ];
</script>

<div class="shell">
  <aside>
    <div class="brand">
      <img src="/icon.svg" alt="" />
      <span>Foto</span>
    </div>
    <nav>
      {#each nav as n}
        <button class:active={view === n.id} onclick={() => (view = n.id)}>
          {#if view === n.id}<span class="pill" in:fade={{ duration: 200 }}></span>{/if}
          <svg viewBox="0 0 24 24"><path d={n.icon} /></svg>
          {n.label}
          {#if n.id === 'import' && sending}<span class="count" in:fly={{ y: -6 }}>{sending}</span>{/if}
        </button>
      {/each}
    </nav>
    <div class="spacer"></div>
    {#if store.task}
      <div class="task" transition:fly={{ y: 10 }}>
        <div class="task-label">{store.task.kind === 'reorganize' ? 'Reorganizing' : 'Importing'} · {store.task.done}{store.task.total ? ` / ${store.task.total}` : ''}</div>
        <div class="task-bar"><div style="transform: scaleX({store.task.total ? store.task.done / store.task.total : 1})" class:indef={!store.task.total}></div></div>
      </div>
    {/if}
    {#if store.app}
      <div class="stats" in:fade>
        <div><b>{store.app.stats.photos.toLocaleString()}</b> photos</div>
        <div><b>{store.app.stats.videos.toLocaleString()}</b> videos</div>
        <div class="muted">{formatBytes(store.app.stats.bytes)} · no duplicates</div>
      </div>
    {/if}
  </aside>

  <section class="main">
    {#key view}
      <div class="view" in:fly={{ y: 14, duration: 380, delay: 60 }} out:fade={{ duration: 100 }}>
        {#if view === 'library'}
          <Library onimport={() => (view = 'import')} />
        {:else if view === 'import'}
          <Import />
        {:else if view === 'phones'}
          <Phones />
        {:else}
          <Organize />
        {/if}
      </div>
    {/key}
  </section>
</div>
<Toasts />

<style>
  .shell {
    display: grid;
    grid-template-columns: 232px 1fr;
    height: 100vh;
    background:
      radial-gradient(60% 40% at 0% 0%, rgba(255, 61, 129, 0.08), transparent 70%),
      radial-gradient(50% 40% at 100% 100%, rgba(124, 92, 255, 0.08), transparent 70%),
      var(--bg);
  }
  aside {
    display: flex;
    flex-direction: column;
    padding: 22px 14px;
    border-right: 1px solid var(--line);
    background: rgba(0, 0, 0, 0.18);
    backdrop-filter: blur(20px);
  }
  .brand {
    display: flex;
    align-items: center;
    gap: 10px;
    font-weight: 750;
    font-size: 1.35rem;
    letter-spacing: -0.03em;
    padding: 0 8px 26px;
  }
  .brand img {
    width: 34px;
    height: 34px;
    filter: drop-shadow(0 4px 14px rgba(255, 61, 129, 0.45));
  }
  nav {
    display: flex;
    flex-direction: column;
    gap: 4px;
  }
  nav button {
    position: relative;
    display: flex;
    align-items: center;
    gap: 12px;
    padding: 10px 12px;
    border: none;
    background: none;
    border-radius: 11px;
    color: var(--muted);
    font-weight: 540;
    text-align: left;
    transition: color 0.2s, background 0.2s;
  }
  nav button:hover {
    color: var(--text);
    background: var(--panel);
  }
  nav button.active {
    color: var(--text);
  }
  .pill {
    position: absolute;
    inset: 0;
    border-radius: 11px;
    background: var(--panel-2);
    border: 1px solid var(--line);
    z-index: -1;
  }
  nav svg {
    width: 19px;
    height: 19px;
    fill: none;
    stroke: currentColor;
    stroke-width: 1.8;
    stroke-linecap: round;
    stroke-linejoin: round;
  }
  nav button.active svg {
    stroke: var(--accent);
  }
  .count {
    margin-left: auto;
    background: var(--grad);
    color: white;
    font-size: 0.72rem;
    font-weight: 700;
    border-radius: 99px;
    padding: 2px 8px;
  }
  .spacer {
    flex: 1;
  }
  .stats {
    padding: 14px 12px;
    border-radius: 14px;
    background: var(--panel);
    border: 1px solid var(--line);
    font-size: 0.85rem;
    line-height: 1.7;
    color: var(--muted);
  }
  .stats b {
    color: var(--text);
    font-variant-numeric: tabular-nums;
  }
  .muted {
    color: var(--faint);
    font-size: 0.78rem;
  }
  .task {
    margin-bottom: 10px;
    padding: 12px;
    border-radius: 14px;
    background: var(--panel);
    border: 1px solid var(--line);
  }
  .task-label {
    font-size: 0.78rem;
    color: var(--muted);
    margin-bottom: 8px;
  }
  .task-bar {
    height: 4px;
    border-radius: 9px;
    background: rgba(255, 255, 255, 0.07);
    overflow: hidden;
  }
  .task-bar div {
    height: 100%;
    background: var(--grad);
    transform-origin: left;
    transition: transform 0.3s var(--ease);
  }
  .task-bar div.indef {
    animation: indef 1.2s ease-in-out infinite;
    transform-origin: center;
  }
  @keyframes indef {
    0% {
      transform: translateX(-100%) scaleX(0.4);
    }
    100% {
      transform: translateX(100%) scaleX(0.4);
    }
  }
  .main {
    position: relative;
    overflow: hidden;
  }
  .view {
    position: absolute;
    inset: 0;
    overflow: auto;
  }
</style>
