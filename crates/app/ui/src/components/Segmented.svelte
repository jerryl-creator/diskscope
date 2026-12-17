<script lang="ts" generics="T extends string">
  // A row of pill buttons choosing one of a few views.
  import { t } from '../lib/i18n';
  import Icon from './Icon.svelte';
  let { value = $bindable(), items }: { value: T; items: [T, string, string][] } = $props();
</script>

<div class="seg" role="tablist">
  {#each items as [v, icon, label]}
    <button role="tab" aria-selected={value === v} class:on={value === v} onclick={() => (value = v)}><Icon name={icon} /> {t(label)}</button>
  {/each}
</div>

<style>
  .seg {
    display: flex;
    gap: 6px;
    flex-wrap: wrap;
  }
  button {
    border-radius: 999px;
    background: transparent;
  }
  button.on {
    background: var(--accent-soft);
    color: var(--accent);
    border-color: color-mix(in srgb, var(--accent) 50%, transparent);
  }
</style>
