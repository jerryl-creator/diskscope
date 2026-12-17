<script lang="ts">
  // Squares coloured by kind; reports how many fit so the caller can ask
  // the backend for that many.
  let { cells, colors, squares = $bindable(600), rows = 30 }: { cells: number[]; colors: string[]; squares?: number; rows?: number } = $props();
  let w = $state(800);
  $effect(() => {
    squares = Math.max(1, Math.floor((w + 2) / 12)) * rows;
  });
</script>

<div class="map" bind:clientWidth={w}>
  {#each cells as c}<i style:background={colors[c] ?? 'var(--track)'}></i>{/each}
</div>

<style>
  .map {
    display: flex;
    flex-wrap: wrap;
    gap: 2px;
    margin: 10px 0 6px;
  }
  i {
    width: 10px;
    height: 10px;
    border-radius: 2px;
  }
</style>
