<script lang="ts">
  import { fly, fade, slide } from 'svelte/transition';
  import { flip } from 'svelte/animate';
  import { store } from './store.svelte';
  import { api } from '../lib/api';

  async function run(f: () => Promise<void>) {
    try {
      await f();
    } catch (e) {
      store.toast('bad', (e as Error).message);
    }
  }
</script>

<section class="card">
  <div class="head">
    <h2>USB cable</h2>
    <span class="sub">Phones, cameras and card readers</span>
  </div>

  {#each store.devices as d (d.id)}
    <div class="dev" animate:flip={{ duration: 300 }} in:fly={{ y: 12, duration: 400 }} out:fade={{ duration: 150 }}>
      <div class="icon {d.kind}" class:busy={d.state === 'importing' || d.state === 'scanning'}>
        {#if d.kind === 'phone'}
          <svg viewBox="0 0 24 24"><rect x="6" y="2.5" width="12" height="19" rx="2.5" /><path d="M10.5 18.5h3" /></svg>
        {:else}
          <svg viewBox="0 0 24 24"><path d="M6 3h9l3 3v15H6z" /><path d="M9 3v4M12 3v4M15 3v4" /></svg>
        {/if}
      </div>
      <div class="info">
        <div class="name">{d.name}</div>
        {#if d.state === 'scanning'}
          <div class="line">
            Looking for photos…{d.done ? ` ${d.done.toLocaleString()} found` : ''}{d.folders_known > 1 ? ` · folder ${Math.min(d.folders_done + 1, d.folders_known)} of ${d.folders_known}` : ''}
          </div>
          {#if d.folders_known > 1}
            <div class="bar"><div style="transform: scaleX({d.folders_done / d.folders_known})"></div></div>
          {/if}
        {:else if d.state === 'error'}
          <div class="line bad">{d.message}</div>
          <div class="hint">Foto looks again every few seconds. Still stuck? Unplug and plug in again with the phone unlocked.</div>
        {:else if d.state === 'importing'}
          <div class="line">Copying {d.done} of {d.new}</div>
          <div class="bar"><div style="transform: scaleX({d.new ? d.done / d.new : 0})"></div></div>
        {:else if d.new > 0}
          <div class="line"><b>{d.new.toLocaleString()}</b> new of {d.total.toLocaleString()} photos and videos</div>
        {:else}
          <div class="line ok">All {d.total.toLocaleString()} already in your library</div>
        {/if}
        <label class="auto">
          <input type="checkbox" checked={d.auto} onchange={(e) => run(() => api.autoDevice(d.id, (e.target as HTMLInputElement).checked))} />
          Import automatically when plugged in
        </label>
      </div>
      <div class="actions">
        {#if d.state === 'ready' && d.new > 0}
          <button class="btn primary" onclick={() => run(() => api.importDevice(d.id))}>Import {d.new.toLocaleString()}</button>
        {/if}
        {#if d.state === 'ready' || d.state === 'error'}
          <button class="btn" onclick={() => run(() => api.scanDevice(d.id))} title="Look at the device again">Scan again</button>
        {/if}
      </div>
    </div>
  {:else}
    <div class="empty" in:fade>
      <div class="plug"><span></span></div>
      <p>Plug in your phone or camera card. Foto notices it by itself.</p>
      <ul>
        <li><b>Android:</b> unlock it and choose <i>File transfer</i> in the USB notification.</li>
        <li><b>iPhone:</b> unlock it and tap <i>Trust</i>. Windows needs the Apple Devices app (or iTunes) for this. For original HEIC files set <i>Settings › Photos › Transfer to Mac or PC › Keep Originals</i>.</li>
      </ul>
    </div>
  {/each}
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
    margin-bottom: 12px;
  }
  h2 {
    margin: 0;
    font-size: 1.15rem;
    letter-spacing: -0.02em;
  }
  .sub {
    color: var(--faint);
    font-size: 0.85rem;
  }
  .dev {
    display: flex;
    gap: 16px;
    align-items: center;
    padding: 14px 0;
    border-top: 1px solid var(--line);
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
  .icon svg {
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
  .bar div {
    height: 100%;
    background: var(--grad);
    transform-origin: left;
    transition: transform 0.4s var(--ease);
  }
  .hint {
    color: var(--faint);
    font-size: 0.78rem;
    margin-top: 4px;
  }
  .actions {
    display: flex;
    gap: 8px;
  }
  .auto {
    display: flex;
    gap: 8px;
    align-items: center;
    font-size: 0.8rem;
    color: var(--faint);
    margin-top: 8px;
    cursor: pointer;
  }
  .auto input {
    accent-color: var(--accent);
  }
  .empty {
    color: var(--muted);
    font-size: 0.88rem;
    line-height: 1.55;
  }
  .empty p {
    margin: 4px 0 8px;
  }
  .empty ul {
    margin: 0;
    padding-left: 1.1em;
    color: var(--faint);
  }
  .empty b {
    color: var(--muted);
  }
  .plug {
    height: 6px;
    width: 120px;
    border-radius: 9px;
    background: rgba(255, 255, 255, 0.06);
    overflow: hidden;
    margin: 4px 0 12px;
  }
  .plug span {
    display: block;
    height: 100%;
    width: 40%;
    background: var(--grad);
    border-radius: 9px;
    animation: seek 2.2s ease-in-out infinite;
  }
  @keyframes seek {
    0% {
      transform: translateX(-100%);
    }
    100% {
      transform: translateX(260%);
    }
  }
</style>
