<script lang="ts">
  // Report text: "✗" lines (or all of them when `bad`) in red.
  let { text, bad = false }: { text: string; bad?: boolean } = $props();
</script>

<div class="lines">
  {#each text.split('\n') as l}<p class:bad={bad || l.trimStart().startsWith('✗')}>{l || ' '}</p>{/each}
</div>

<style>
  .lines {
    font-size: 13px;
    max-height: 360px;
    overflow: auto;
    margin: 8px 0;
  }
  p {
    margin: 1px 0;
    white-space: pre-wrap;
  }
  .bad {
    color: var(--red);
  }
</style>
