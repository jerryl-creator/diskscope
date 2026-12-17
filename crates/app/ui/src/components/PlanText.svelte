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
    border: 1px solid var(--border);
    border-radius: 10px;
    padding: 10px 14px;
    margin-top: 10px;
    font-size: 13px;
  }
  p {
    margin: 2px 0;
    white-space: pre-wrap;
  }
</style>
