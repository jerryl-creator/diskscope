<script lang="ts">
  // A centred dialog over a dimmed window; Escape or the backdrop closes it.
  import type { Snippet } from 'svelte';
  let { onclose, width = 620, children }: { onclose: () => void; width?: number; children: Snippet } = $props();
</script>

<svelte:window onkeydown={(e) => e.key === 'Escape' && onclose()} />

<div class="back" role="presentation" onclick={(e) => e.target === e.currentTarget && onclose()}>
  <div class="dialog card" role="dialog" aria-modal="true" style:width="{width}px">
    {@render children()}
  </div>
</div>

<style>
  .back {
    position: fixed;
    inset: 0;
    z-index: 40;
    background: rgb(0 0 0 / 0.55);
    backdrop-filter: blur(3px);
    display: flex;
    align-items: center;
    justify-content: center;
    animation: fade 0.15s;
  }
  .dialog {
    max-width: calc(100vw - 40px);
    max-height: calc(100vh - 60px);
    overflow: auto;
    padding: 22px 24px;
    box-shadow: var(--shadow-pop);
    border-color: var(--border);
    animation: rise 0.2s var(--ease);
  }
  @keyframes fade {
    from {
      opacity: 0;
    }
  }
  @keyframes rise {
    from {
      transform: translateY(10px) scale(0.98);
    }
  }
</style>
