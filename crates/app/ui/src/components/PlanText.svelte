<script lang="ts">
  // A dry run's text: "! " lines are warnings, "✗ " lines stop the action.
  import { RED, YELLOW } from '../lib/format';
  let { text }: { text: string } = $props();
</script>

<div class="plan">
  {#each text.split('\n') as l}
    {#if l.startsWith('! ')}<p style:color={YELLOW}>⚠ {l.slice(2)}</p>
    {:else if l.startsWith('✗ ')}<p style:color={RED}>✗ {l.slice(2)}</p>
    {:else}<p class="weak">{l}</p>{/if}
  {/each}
</div>

<style>
  .plan {
    background: var(--bg);
    border: 1px solid var(--line);
    border-radius: var(--radius);
    padding: 10px 14px;
    font-size: var(--fs-sm);
  }
  p {
    margin: 2px 0;
    white-space: pre-wrap;
  }
</style>
