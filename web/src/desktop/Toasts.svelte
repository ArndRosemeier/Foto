<script lang="ts">
  import { fly, fade } from 'svelte/transition';
  import { flip } from 'svelte/animate';
  import { store } from './store.svelte';
</script>

<div class="toasts">
  {#each store.toasts as t (t.id)}
    <div class="toast {t.kind}" animate:flip={{ duration: 250 }} in:fly={{ x: 40, duration: 400 }} out:fade={{ duration: 200 }}>
      <i></i>{t.text}
    </div>
  {/each}
</div>

<style>
  .toasts {
    position: fixed;
    right: 22px;
    bottom: 22px;
    display: flex;
    flex-direction: column;
    gap: 8px;
    z-index: 100;
    pointer-events: none;
  }
  .toast {
    display: flex;
    align-items: center;
    gap: 10px;
    background: rgba(24, 27, 36, 0.92);
    backdrop-filter: blur(16px);
    border: 1px solid var(--line);
    border-radius: 13px;
    padding: 11px 16px;
    font-size: 0.88rem;
    max-width: 420px;
    box-shadow: 0 18px 40px -18px rgba(0, 0, 0, 0.9);
  }
  .toast i {
    width: 8px;
    height: 8px;
    border-radius: 50%;
    flex: none;
    background: var(--accent-2);
  }
  .toast.ok i {
    background: var(--ok);
  }
  .toast.bad i {
    background: var(--bad);
  }
</style>
