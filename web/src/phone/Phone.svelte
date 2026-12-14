<script lang="ts">
  import { onMount, untrack } from 'svelte';
  import { fly, scale, fade } from 'svelte/transition';
  import { flip } from 'svelte/animate';
  import { Tween } from 'svelte/motion';
  import { cubicOut } from 'svelte/easing';
  import { Uploader, type Item } from '../lib/uploader';
  import { formatBytes, isVideo } from '../lib/media';

  // The pairing token arrives in the QR link (#t=...) and is kept for next time.
  const fromLink = new URLSearchParams(location.hash.slice(1)).get('t');
  if (fromLink) {
    localStorage.setItem('foto.token', fromLink);
    history.replaceState(null, '', location.pathname);
  }
  const token = localStorage.getItem('foto.token') ?? '';

  function guessDevice(): string {
    const ua = navigator.userAgent;
    if (/iPhone/.test(ua)) return 'iPhone';
    if (/iPad/.test(ua)) return 'iPad';
    const m = ua.match(/Android [\d.]+; ([^;)]+?)(?: Build|\))/);
    if (m && m[1] && !/^K$/.test(m[1])) return m[1].trim();
    if (/Android/.test(ua)) return 'Android phone';
    return 'Phone';
  }
  let device = $state(localStorage.getItem('foto.device') ?? guessDevice());
  let editingName = $state(false);
  let library = $state('');
  let connected = $state<'unknown' | 'ok' | 'off'>('unknown');

  let tick = $state(0);
  const up = new Uploader({ token, device: untrack(() => device), onChange: () => tick++ });
  let picker: HTMLInputElement | undefined = $state();

  const totals = $derived.by(() => {
    void tick;
    return up.totals;
  });
  const status = $derived.by(() => {
    void tick;
    return { ...up.status };
  });
  const items = $derived.by(() => {
    void tick;
    return [...up.items];
  });
  const active = $derived(items.filter((i) => i.state === 'sending' || i.state === 'verifying'));
  const finished = $derived(
    items.filter((i) => ['done', 'duplicate', 'failed'].includes(i.state)).slice(-30).reverse(),
  );
  const fraction = $derived(totals.bytes === 0 ? (totals.files > 0 && totals.known === totals.files ? 1 : 0) : totals.sentBytes / totals.bytes);
  const ring = new Tween(0, { duration: 600, easing: cubicOut });
  $effect(() => {
    ring.target = fraction;
  });
  const allDone = $derived(totals.files > 0 && !status.running && totals.done + totals.duplicate + totals.known + totals.failed === totals.files);

  onMount(async () => {
    if (!token) return;
    try {
      const res = await fetch('/m/hello', {
        method: 'POST',
        headers: { 'content-type': 'application/json', 'x-foto-token': token },
        body: JSON.stringify({ device }),
      });
      if (res.status === 401) {
        up.status.unpaired = true;
        tick++;
      } else {
        library = (await res.json()).library;
        connected = 'ok';
      }
    } catch {
      connected = 'off';
    }
  });

  function picked(e: Event) {
    const files = Array.from((e.target as HTMLInputElement).files ?? []);
    (e.target as HTMLInputElement).value = '';
    if (!files.length) return;
    up.add(files);
    up.run();
  }

  function saveName() {
    device = device.trim() || guessDevice();
    localStorage.setItem('foto.device', device);
    up.setDevice(device);
    editingName = false;
  }

  const label: Record<string, string> = {
    done: 'Saved',
    duplicate: 'Already there',
    failed: 'Failed',
  };
  const C = 2 * Math.PI * 88;
</script>

<main>
  <header>
    <div class="brand">
      <img src="/icon.svg" alt="" />
      <span>Foto</span>
    </div>
    <div class="conn" class:ok={connected === 'ok' && !status.waiting} class:off={connected === 'off' || status.waiting}>
      <i></i>
      {#if status.waiting}Reconnecting…{:else if connected === 'ok'}{library}{:else if connected === 'off'}Offline{:else}…{/if}
    </div>
  </header>

  {#if !token || status.unpaired}
    <section class="card center" in:fly={{ y: 20, duration: 500 }}>
      <div class="big-emoji">📷</div>
      <h2>Scan the code on your computer</h2>
      <p>Open Foto on your computer, go to <b>Import</b>, and scan the QR code with this phone's camera.</p>
    </section>
  {:else}
    <section class="hero" in:fly={{ y: 24, duration: 600 }}>
      <div class="ring-wrap" class:spin={status.running && totals.sentBytes === 0}>
        <svg viewBox="0 0 200 200">
          <defs>
            <linearGradient id="rg" x1="0" y1="0" x2="1" y2="1">
              <stop offset="0" stop-color="#ff7a59" /><stop offset=".5" stop-color="#ff3d81" /><stop offset="1" stop-color="#7c5cff" />
            </linearGradient>
          </defs>
          <circle cx="100" cy="100" r="88" class="track" />
          <circle
            cx="100" cy="100" r="88" class="bar"
            stroke-dasharray={C}
            stroke-dashoffset={C * (1 - ring.current)}
          />
        </svg>
        <div class="ring-text">
          {#if totals.files === 0}
            <b>Ready</b><span>to send</span>
          {:else if allDone}
            <b in:scale={{ start: 0.6, duration: 500, easing: cubicOut }}>✓</b><span>All safe</span>
          {:else}
            <b>{Math.round(ring.current * 100)}%</b>
            <span>{formatBytes(totals.sentBytes)} of {formatBytes(totals.bytes)}</span>
          {/if}
        </div>
      </div>

      {#if totals.files > 0}
        <div class="chips" in:fade>
          <div class="chip"><b>{totals.done}</b> saved</div>
          <div class="chip"><b>{totals.known + totals.duplicate}</b> already there</div>
          {#if totals.failed}<div class="chip bad"><b>{totals.failed}</b> failed</div>{/if}
          <div class="chip"><b>{totals.files - totals.done - totals.duplicate - totals.known - totals.failed}</b> to go</div>
        </div>
      {/if}

      <button class="btn primary pick" onclick={() => picker?.click()}>
        {totals.files ? 'Add more' : 'Choose photos & videos'}
      </button>
      <input bind:this={picker} type="file" multiple accept="image/*,video/*" onchange={picked} hidden />
      {#if totals.failed && !status.running}
        <button class="btn" onclick={() => { up.retryFailed(); up.run(); }}>Try failed ones again</button>
      {/if}
      {#if status.running}
        <p class="hint" in:fade>Keep this page open and the screen on. If Wi-Fi drops, it carries on by itself.</p>
      {/if}
    </section>

    {#if active.length}
      <section class="list">
        {#each active as it (it.key)}
          <div class="row live" in:fly={{ x: -16, duration: 350 }} out:fade={{ duration: 150 }}>
            <div class="icon">{isVideo(it.file.name) ? '🎬' : '🖼️'}</div>
            <div class="meta">
              <div class="name">{it.file.name}</div>
              <div class="bar-mini"><div style="transform: scaleX({it.file.size ? it.sent / it.file.size : 1})"></div></div>
            </div>
            <div class="state">{it.state === 'verifying' ? 'Checking' : formatBytes(it.sent)}</div>
          </div>
        {/each}
      </section>
    {/if}

    {#if finished.length}
      <section class="list">
        {#each finished as it (it.key)}
          <div class="row" animate:flip={{ duration: 300 }} in:fly={{ y: -10, duration: 300 }}>
            <div class="icon">{isVideo(it.file.name) ? '🎬' : '🖼️'}</div>
            <div class="meta">
              <div class="name">{it.file.name}</div>
              <div class="sub">{it.error ?? it.path ?? ''}</div>
            </div>
            <div class="badge {it.state}">{label[it.state]}</div>
          </div>
        {/each}
      </section>
    {/if}

    <footer>
      {#if editingName}
        <form onsubmit={(e) => { e.preventDefault(); saveName(); }}>
          <input class="field" bind:value={device} />
          <button class="btn">Save</button>
        </form>
      {:else}
        <button class="link" onclick={() => (editingName = true)}>Sending as <b>{device}</b> · change</button>
      {/if}
    </footer>
  {/if}
</main>

<style>
  main {
    min-height: 100dvh;
    padding: max(env(safe-area-inset-top), 14px) 18px 40px;
    background:
      radial-gradient(120% 60% at 50% -10%, rgba(255, 61, 129, 0.18), transparent 60%),
      radial-gradient(80% 50% at 100% 0%, rgba(124, 92, 255, 0.16), transparent 60%),
      var(--bg);
    max-width: 560px;
    margin: 0 auto;
  }
  header {
    display: flex;
    justify-content: space-between;
    align-items: center;
    padding: 6px 2px 18px;
  }
  .brand {
    display: flex;
    gap: 9px;
    align-items: center;
    font-weight: 700;
    font-size: 1.2rem;
    letter-spacing: -0.02em;
  }
  .brand img {
    width: 30px;
    height: 30px;
  }
  .conn {
    display: flex;
    align-items: center;
    gap: 8px;
    font-size: 0.82rem;
    color: var(--muted);
    background: var(--panel);
    border: 1px solid var(--line);
    padding: 6px 11px;
    border-radius: 99px;
    max-width: 55%;
    white-space: nowrap;
    overflow: hidden;
    text-overflow: ellipsis;
  }
  .conn i {
    width: 8px;
    height: 8px;
    border-radius: 50%;
    background: var(--faint);
    flex: none;
  }
  .conn.ok i {
    background: var(--ok);
    animation: pulse-ring 1.8s infinite;
  }
  .conn.off i {
    background: var(--warn);
  }
  .hero {
    display: flex;
    flex-direction: column;
    align-items: center;
    gap: 16px;
    padding: 10px 0 18px;
  }
  .ring-wrap {
    position: relative;
    width: min(70vw, 260px);
    aspect-ratio: 1;
  }
  .ring-wrap svg {
    width: 100%;
    height: 100%;
    transform: rotate(-90deg);
  }
  .ring-wrap.spin svg {
    animation: spin 1.4s linear infinite;
  }
  @keyframes spin {
    to {
      transform: rotate(270deg);
    }
  }
  .track {
    fill: none;
    stroke: rgba(255, 255, 255, 0.07);
    stroke-width: 12;
  }
  .bar {
    fill: none;
    stroke: url(#rg);
    stroke-width: 12;
    stroke-linecap: round;
    filter: drop-shadow(0 0 10px rgba(255, 61, 129, 0.55));
  }
  .ring-text {
    position: absolute;
    inset: 0;
    display: flex;
    flex-direction: column;
    align-items: center;
    justify-content: center;
    gap: 4px;
  }
  .ring-text b {
    font-size: 2.6rem;
    letter-spacing: -0.04em;
    font-variant-numeric: tabular-nums;
  }
  .ring-text span {
    color: var(--muted);
    font-size: 0.85rem;
  }
  .chips {
    display: flex;
    flex-wrap: wrap;
    justify-content: center;
    gap: 8px;
  }
  .chip {
    background: var(--panel);
    border: 1px solid var(--line);
    border-radius: 99px;
    padding: 6px 12px;
    font-size: 0.82rem;
    color: var(--muted);
  }
  .chip b {
    color: var(--text);
    font-variant-numeric: tabular-nums;
  }
  .chip.bad b {
    color: var(--bad);
  }
  .pick {
    width: 100%;
    padding: 1rem;
    font-size: 1.05rem;
    border-radius: 16px;
  }
  .hint {
    color: var(--muted);
    font-size: 0.82rem;
    text-align: center;
    margin: 0;
  }
  .list {
    background: var(--panel);
    border: 1px solid var(--line);
    border-radius: 18px;
    padding: 6px;
    margin-bottom: 14px;
  }
  .row {
    display: flex;
    align-items: center;
    gap: 12px;
    padding: 10px;
    border-radius: 12px;
  }
  .row + .row {
    border-top: 1px solid var(--line);
  }
  .icon {
    font-size: 1.3rem;
  }
  .meta {
    flex: 1;
    min-width: 0;
  }
  .name {
    font-size: 0.92rem;
    white-space: nowrap;
    overflow: hidden;
    text-overflow: ellipsis;
  }
  .sub {
    font-size: 0.75rem;
    color: var(--faint);
    white-space: nowrap;
    overflow: hidden;
    text-overflow: ellipsis;
  }
  .bar-mini {
    height: 5px;
    background: rgba(255, 255, 255, 0.07);
    border-radius: 9px;
    overflow: hidden;
    margin-top: 6px;
  }
  .bar-mini div {
    height: 100%;
    background: var(--grad);
    transform-origin: left;
    transition: transform 0.4s var(--ease);
  }
  .state {
    font-size: 0.78rem;
    color: var(--muted);
    font-variant-numeric: tabular-nums;
  }
  .badge {
    font-size: 0.72rem;
    padding: 4px 9px;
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
  .card {
    background: var(--panel);
    border: 1px solid var(--line);
    border-radius: 22px;
    padding: 28px 22px;
  }
  .center {
    text-align: center;
  }
  .big-emoji {
    font-size: 3rem;
  }
  .card p {
    color: var(--muted);
    line-height: 1.5;
  }
  footer {
    text-align: center;
    margin-top: 10px;
  }
  footer form {
    display: flex;
    gap: 8px;
  }
  .link {
    background: none;
    border: none;
    color: var(--muted);
    font-size: 0.85rem;
  }
</style>
