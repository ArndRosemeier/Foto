<script lang="ts">
  import { onMount, untrack } from 'svelte';
  import { fade, fly } from 'svelte/transition';
  import { api, type MediaItem } from '../lib/api';
  import { formatBytes } from '../lib/media';

  let { items, index, from, onclose }: { items: MediaItem[]; index: number; from: DOMRect | null; onclose: () => void } = $props();
  let i = $state(untrack(() => index));
  const item = $derived(items[i]);
  let stage: HTMLElement | undefined = $state();
  let dir = $state(0);
  let showInfo = $state(localStorage.getItem('foto.info') !== '0');
  let full = $state<'loading' | 'ok' | 'thumb' | 'none'>('loading');
  $effect(() => localStorage.setItem('foto.info', showInfo ? '1' : '0'));

  function go(d: number) {
    const n = i + d;
    if (n < 0 || n >= items.length) return;
    dir = d;
    full = 'loading';
    i = n;
  }

  function key(e: KeyboardEvent) {
    if (e.key === 'Escape') onclose();
    else if (e.key === 'ArrowRight') go(1);
    else if (e.key === 'ArrowLeft') go(-1);
    else if (e.key === 'i') showInfo = !showInfo;
  }

  // Grow the picture out of the tile it was opened from.
  onMount(() => {
    if (!from || !stage) return;
    const to = stage.getBoundingClientRect();
    const sx = from.width / to.width;
    const sy = from.height / to.height;
    const s = Math.max(sx, sy);
    const dx = from.left + from.width / 2 - (to.left + to.width / 2);
    const dy = from.top + from.height / 2 - (to.top + to.height / 2);
    stage.animate(
      [
        { transform: `translate(${dx}px, ${dy}px) scale(${s})`, opacity: 0.6, borderRadius: '30px' },
        { transform: 'none', opacity: 1, borderRadius: '0px' },
      ],
      { duration: 480, easing: 'cubic-bezier(0.22, 1, 0.36, 1)' },
    );
  });

  function when(s: string) {
    const d = new Date(s);
    return isNaN(+d) ? s : d.toLocaleString(undefined, { dateStyle: 'full', timeStyle: 'short' });
  }
</script>

<svelte:window onkeydown={key} />

<div class="overlay" transition:fade={{ duration: 220 }} onclick={onclose} role="presentation">
  <div class="top" onclick={(e) => e.stopPropagation()} role="presentation">
    <div class="title">{item.original_name}<span>{i + 1} / {items.length}</span></div>
    <div class="actions">
      <button class="btn" onclick={() => api.reveal(item.id)}>Show in folder</button>
      <button class="btn" class:on={showInfo} onclick={() => (showInfo = !showInfo)}>Info</button>
      <button class="btn close" onclick={onclose} aria-label="Close">✕</button>
    </div>
  </div>

  <div class="body">
    <div class="stage" bind:this={stage} onclick={(e) => e.stopPropagation()} role="presentation">
      {#key item.id}
        <div class="slide" in:fly={{ x: dir * 60, duration: 380, opacity: 0 }}>
          {#if item.kind === 'video'}
            <!-- svelte-ignore a11y_media_has_caption -->
            <video src={api.file(item.id)} controls autoplay playsinline></video>
          {:else}
            {#if full !== 'ok'}
              <img class="under" src={api.thumb(item.id)} alt="" onerror={() => full === 'thumb' && (full = 'none')} />
            {/if}
            <img
              class="full"
              class:ready={full === 'ok'}
              src={api.file(item.id)}
              alt={item.original_name}
              onload={() => (full = 'ok')}
              onerror={() => (full = 'thumb')}
            />
            {#if full === 'thumb' || full === 'none'}
              <div class="note">This format can't be shown here at full size. "Show in folder" opens it.</div>
            {/if}
          {/if}
        </div>
      {/key}
    </div>
    {#if showInfo}
      <aside class="info" transition:fly={{ x: 40, duration: 300 }} onclick={(e) => e.stopPropagation()} role="presentation">
        <dl>
          <dt>Taken</dt><dd>{when(item.taken_at)}</dd>
          <dt>Camera</dt><dd>{item.camera ?? '—'}</dd>
          <dt>From</dt><dd>{item.source}</dd>
          <dt>Size</dt><dd>{formatBytes(item.size)}</dd>
          <dt>Stored at</dt><dd class="path">{item.rel_path}</dd>
          <dt>Fingerprint</dt><dd class="path">{item.hash.slice(0, 24)}…</dd>
          <dt>Added</dt><dd>{when(item.imported_at)}</dd>
        </dl>
      </aside>
    {/if}
  </div>

  {#if i > 0}
    <button class="nav prev" onclick={(e) => { e.stopPropagation(); go(-1); }} aria-label="Previous">‹</button>
  {/if}
  {#if i < items.length - 1}
    <button class="nav next" class:shift={showInfo} onclick={(e) => { e.stopPropagation(); go(1); }} aria-label="Next">›</button>
  {/if}
</div>

<style>
  .overlay {
    position: fixed;
    inset: 0;
    z-index: 50;
    background: rgba(6, 7, 10, 0.92);
    backdrop-filter: blur(24px) saturate(1.3);
    display: flex;
    flex-direction: column;
  }
  .top {
    display: flex;
    justify-content: space-between;
    align-items: center;
    padding: 14px 20px;
  }
  .title {
    font-weight: 600;
    display: flex;
    gap: 12px;
    align-items: baseline;
  }
  .title span {
    color: var(--faint);
    font-size: 0.82rem;
    font-weight: 500;
  }
  .actions {
    display: flex;
    gap: 8px;
  }
  .btn.on {
    border-color: rgba(255, 61, 129, 0.5);
  }
  .close {
    width: 40px;
    padding: 0.6rem 0;
  }
  .body {
    flex: 1;
    display: flex;
    min-height: 0;
    padding: 0 20px 20px;
    gap: 16px;
  }
  .stage {
    flex: 1;
    position: relative;
    min-width: 0;
    overflow: hidden;
  }
  .slide {
    position: absolute;
    inset: 0;
    display: flex;
    align-items: center;
    justify-content: center;
  }
  .slide img,
  .slide video {
    max-width: 100%;
    max-height: 100%;
    object-fit: contain;
    border-radius: 6px;
    box-shadow: 0 30px 80px -20px rgba(0, 0, 0, 0.9);
  }
  .under {
    position: absolute;
    width: 100%;
    height: 100%;
    filter: blur(0.5px);
  }
  .full {
    opacity: 0;
    transition: opacity 0.35s var(--ease);
  }
  .full.ready {
    opacity: 1;
  }
  .note {
    position: absolute;
    bottom: 14px;
    left: 50%;
    transform: translateX(-50%);
    background: rgba(0, 0, 0, 0.6);
    padding: 8px 14px;
    border-radius: 10px;
    font-size: 0.82rem;
    color: var(--muted);
  }
  .info {
    width: 290px;
    background: var(--panel);
    border: 1px solid var(--line);
    border-radius: 16px;
    padding: 18px;
    overflow: auto;
  }
  dl {
    margin: 0;
  }
  dt {
    color: var(--faint);
    font-size: 0.72rem;
    text-transform: uppercase;
    letter-spacing: 0.08em;
    margin-top: 14px;
  }
  dt:first-child {
    margin-top: 0;
  }
  dd {
    margin: 4px 0 0;
    font-size: 0.9rem;
  }
  .path {
    font-family: ui-monospace, 'Cascadia Code', monospace;
    font-size: 0.78rem;
    word-break: break-all;
    color: var(--muted);
  }
  .nav {
    position: absolute;
    top: 50%;
    transform: translateY(-50%);
    width: 52px;
    height: 52px;
    border-radius: 50%;
    border: 1px solid var(--line);
    background: rgba(255, 255, 255, 0.06);
    font-size: 1.8rem;
    line-height: 1;
    transition: background 0.2s, transform 0.3s var(--spring);
  }
  .nav:hover {
    background: rgba(255, 255, 255, 0.14);
    transform: translateY(-50%) scale(1.08);
  }
  .prev {
    left: 24px;
  }
  .next {
    right: 24px;
    transition: right 0.3s var(--ease), background 0.2s, transform 0.3s var(--spring);
  }
  .next.shift {
    right: 330px;
  }
</style>
