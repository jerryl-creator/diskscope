<script lang="ts" module>
  // One right-click menu for the whole window.
  export interface Item {
    icon: string;
    label: string;
    run: () => void;
    danger?: boolean;
  }
  let open = $state<{ x: number; y: number; items: Item[] } | null>(null);
  export function showMenu(e: MouseEvent, items: Item[]) {
    e.preventDefault();
    open = { x: e.clientX, y: e.clientY, items };
  }
</script>

<script lang="ts">
  import Icon from './Icon.svelte';
</script>

<svelte:window onclick={() => (open = null)} onkeydown={(e) => e.key === 'Escape' && (open = null)} onblur={() => (open = null)} />

{#if open}
  <div class="menu" role="menu" style:left="{Math.min(open.x, innerWidth - 230)}px" style:top="{Math.min(open.y, innerHeight - open.items.length * 38 - 12)}px">
    {#each open.items as it}
      <button role="menuitem" class:danger={it.danger} onclick={() => { open = null; it.run(); }}>
        <Icon name={it.icon} size={15} />
        {it.label}
      </button>
    {/each}
  </div>
{/if}

<style>
  .menu {
    position: fixed;
    z-index: 50;
    min-width: 220px;
    background: var(--card);
    border: 1px solid var(--border);
    border-radius: 12px;
    padding: 5px;
    box-shadow: 0 10px 30px rgb(0 0 0 / 0.35);
    display: flex;
    flex-direction: column;
    animation: pop 0.12s var(--ease);
  }
  @keyframes pop {
    from {
      opacity: 0;
      transform: scale(0.97);
    }
  }
  button {
    border: none;
    background: none;
    justify-content: flex-start;
    border-radius: 8px;
    padding: 8px 10px;
  }
  button:hover {
    background: var(--track);
  }
  .danger {
    color: var(--red);
  }
</style>
