<script lang="ts">
  import { fade, fly } from 'svelte/transition';
  import { store } from './store.svelte';
  import { api, type MediaItem } from '../lib/api';
  import { extension } from '../lib/media';
  import Lightbox from './Lightbox.svelte';

  let { onimport }: { onimport: () => void } = $props();

  let size = $state(Number(localStorage.getItem('foto.tile') ?? 180));
  $effect(() => localStorage.setItem('foto.tile', String(size)));
  let query = $state('');
  let shown = $state(600);
  let open = $state<{ index: number; from: DOMRect | null } | null>(null);

  const MONTHS = ['January', 'February', 'March', 'April', 'May', 'June', 'July', 'August', 'September', 'October', 'November', 'December'];

  const filtered = $derived.by(() => {
    const q = query.trim().toLowerCase();
    if (!q) return store.items;
    return store.items.filter(
      (i) => i.rel_path.toLowerCase().includes(q) || (i.camera ?? '').toLowerCase().includes(q) || i.source.toLowerCase().includes(q) || i.taken_at.startsWith(q),
    );
  });

  const groups = $derived.by(() => {
    const out: { key: string; title: string; year: string; items: { item: MediaItem; index: number }[] }[] = [];
    filtered.slice(0, shown).forEach((item, index) => {
      const key = item.taken_at.slice(0, 7);
      let g = out[out.length - 1];
      if (!g || g.key !== key) {
        g = { key, title: MONTHS[Number(key.slice(5, 7)) - 1] ?? key, year: key.slice(0, 4), items: [] };
        out.push(g);
      }
      g.items.push({ item, index });
    });
    return out;
  });

  function more(node: HTMLElement) {
    const io = new IntersectionObserver((es) => {
      if (es.some((e) => e.isIntersecting)) shown += 600;
    }, { rootMargin: '1200px' });
    io.observe(node);
    return { destroy: () => io.disconnect() };
  }

  /** Loads a tile's picture only when it scrolls near the view. */
  function lazy(node: HTMLElement, onvisible: () => void) {
    const io = new IntersectionObserver(
      (es) => {
        if (!es.some((e) => e.isIntersecting)) return;
        io.disconnect();
        onvisible();
      },
      { rootMargin: '400px' },
    );
    io.observe(node);
    return { destroy: () => io.disconnect() };
  }

  let visible = $state(new Set<number>());
  let failed = $state(new Set<number>());

  function openAt(index: number, e: MouseEvent) {
    const el = (e.currentTarget as HTMLElement).querySelector('img,video,.ph');
    open = { index, from: el ? el.getBoundingClientRect() : null };
  }
</script>

<div class="page">
  <header>
    <div>
      <h1>Library</h1>
      {#if store.app}
        <p class="sub">{store.app.library}</p>
      {/if}
    </div>
    <div class="tools">
      <input class="field search" placeholder="Search name, camera, phone, 2024-05…" bind:value={query} />
      <input type="range" min="110" max="320" bind:value={size} title="Tile size" />
    </div>
  </header>

  {#if store.loaded && store.items.length === 0}
    <div class="empty" in:fly={{ y: 20, duration: 500 }}>
      <div class="orb"></div>
      <h2>Your library is empty</h2>
      <p>Send photos from your phone over Wi-Fi, or import a folder from a camera card.</p>
      <button class="btn primary" onclick={onimport}>Import photos</button>
    </div>
  {/if}

  {#each groups as g (g.key)}
    <section class="group">
      <h3><span>{g.title}</span> <span class="year">{g.year}</span> <span class="n">{g.items.length}</span></h3>
      <div class="grid" style="--tile: {size}px">
        {#each g.items as { item, index } (item.id)}
          <button
            class="tile"
            class:fresh={store.fresh.has(item.id)}
            style="--d: {Math.min(index % 40, 24) * 18}ms"
            onclick={(e) => openAt(index, e)}
            use:lazy={() => (visible = new Set([...visible, item.id]))}
            title={item.rel_path}
          >
            {#if visible.has(item.id)}
              {#if item.kind === 'video'}
                <video src={`${api.file(item.id)}#t=0.5`} preload="metadata" muted playsinline></video>
                <span class="tag">▶</span>
              {:else if !failed.has(item.id)}
                <img
                  src={api.thumb(item.id)}
                  alt={item.original_name}
                  loading="lazy"
                  onload={(e) => (e.currentTarget as HTMLElement).classList.add('in')}
                  onerror={() => (failed = new Set([...failed, item.id]))}
                />
              {:else}
                <div class="ph"><b>{extension(item.original_name).toUpperCase()}</b><span>{item.original_name}</span></div>
              {/if}
            {/if}
            {#if item.missing}<span class="tag warn">missing</span>{/if}
          </button>
        {/each}
      </div>
    </section>
  {/each}
  {#if shown < filtered.length}
    <div use:more class="sentinel"></div>
  {/if}
</div>

{#if open}
  <Lightbox items={filtered} index={open.index} from={open.from} onclose={() => (open = null)} />
{/if}

<style>
  .page {
    padding: 26px 34px 60px;
  }
  header {
    display: flex;
    justify-content: space-between;
    align-items: flex-end;
    gap: 20px;
    position: sticky;
    top: -26px;
    padding: 26px 0 16px;
    margin-top: -26px;
    z-index: 5;
    background: linear-gradient(var(--bg) 70%, transparent);
  }
  h1 {
    margin: 0;
    font-size: 2rem;
    letter-spacing: -0.04em;
  }
  .sub {
    margin: 4px 0 0;
    color: var(--faint);
    font-size: 0.82rem;
  }
  .tools {
    display: flex;
    gap: 14px;
    align-items: center;
  }
  .search {
    width: 300px;
  }
  input[type='range'] {
    accent-color: var(--accent);
    width: 110px;
  }
  .group {
    margin-top: 18px;
  }
  h3 {
    font-size: 1.05rem;
    font-weight: 650;
    margin: 0 0 12px;
    display: flex;
    align-items: baseline;
    gap: 8px;
    letter-spacing: -0.01em;
  }
  .year {
    color: var(--muted);
    font-weight: 500;
  }
  .n {
    color: var(--faint);
    font-size: 0.78rem;
    font-weight: 500;
  }
  .grid {
    display: grid;
    grid-template-columns: repeat(auto-fill, minmax(var(--tile), 1fr));
    gap: 6px;
  }
  .tile {
    position: relative;
    aspect-ratio: 1;
    border: none;
    padding: 0;
    border-radius: 10px;
    overflow: hidden;
    background: var(--panel);
    animation: tile-in 0.55s var(--ease) both;
    animation-delay: var(--d);
    transition: transform 0.35s var(--spring), box-shadow 0.35s var(--ease);
  }
  .tile:hover {
    transform: translateY(-3px) scale(1.025);
    box-shadow: 0 18px 40px -16px rgba(0, 0, 0, 0.8), 0 0 0 1px rgba(255, 255, 255, 0.12);
    z-index: 2;
  }
  .tile.fresh {
    animation: fresh 1.4s var(--ease) both;
  }
  @keyframes tile-in {
    from {
      opacity: 0;
      transform: translateY(10px) scale(0.96);
    }
  }
  @keyframes fresh {
    0% {
      opacity: 0;
      transform: scale(0.6);
      box-shadow: 0 0 0 0 rgba(255, 61, 129, 0.9);
    }
    40% {
      opacity: 1;
      transform: scale(1.04);
      box-shadow: 0 0 0 6px rgba(255, 61, 129, 0.5);
    }
    100% {
      transform: scale(1);
      box-shadow: 0 0 0 0 rgba(255, 61, 129, 0);
    }
  }
  .tile img,
  .tile video {
    width: 100%;
    height: 100%;
    object-fit: cover;
    display: block;
  }
  .tile img {
    opacity: 0;
    transform: scale(1.06);
    transition: opacity 0.5s var(--ease), transform 0.8s var(--ease);
  }
  .tile img:global(.in) {
    opacity: 1;
    transform: none;
  }
  .ph {
    width: 100%;
    height: 100%;
    display: flex;
    flex-direction: column;
    align-items: center;
    justify-content: center;
    gap: 6px;
    background: linear-gradient(135deg, rgba(255, 122, 89, 0.12), rgba(124, 92, 255, 0.12));
    padding: 10px;
  }
  .ph b {
    font-size: 1.1rem;
    letter-spacing: 0.08em;
  }
  .ph span {
    font-size: 0.7rem;
    color: var(--muted);
    max-width: 100%;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }
  .tag {
    position: absolute;
    left: 8px;
    bottom: 8px;
    font-size: 0.7rem;
    background: rgba(0, 0, 0, 0.55);
    backdrop-filter: blur(6px);
    padding: 3px 7px;
    border-radius: 7px;
  }
  .tag.warn {
    left: auto;
    right: 8px;
    color: var(--warn);
  }
  .empty {
    margin: 12vh auto 0;
    max-width: 420px;
    text-align: center;
    position: relative;
  }
  .empty p {
    color: var(--muted);
    line-height: 1.55;
    margin-bottom: 22px;
  }
  .orb {
    width: 120px;
    height: 120px;
    margin: 0 auto 18px;
    border-radius: 50%;
    background: var(--grad);
    filter: blur(2px);
    box-shadow: 0 0 80px rgba(255, 61, 129, 0.5);
    animation: float 5s ease-in-out infinite;
  }
  @keyframes float {
    50% {
      transform: translateY(-12px) scale(1.04);
      filter: blur(4px) hue-rotate(30deg);
    }
  }
  .sentinel {
    height: 1px;
  }
</style>
