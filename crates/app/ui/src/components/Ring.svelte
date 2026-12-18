<script lang="ts">
  // A usage ring with a number in the middle.
  let { frac, size = 96, color = 'var(--accent)', center, under }: { frac: number | null; size?: number; color?: string; center: string; under: string } =
    $props();
  const r = $derived(size / 2 - 7);
  const c = $derived(2 * Math.PI * r);
</script>

<div class="ring" style:width="{size}px" style:height="{size}px">
  <svg width={size} height={size} viewBox="0 0 {size} {size}">
    <circle cx={size / 2} cy={size / 2} {r} fill="none" stroke="var(--track)" stroke-width="9" />
    {#if frac != null}
      <circle
        cx={size / 2}
        cy={size / 2}
        {r}
        fill="none"
        stroke={color}
        stroke-width="9"
        stroke-linecap="round"
        stroke-dasharray="{c * frac} {c}"
        transform="rotate(-90 {size / 2} {size / 2})"
        style="transition: stroke-dasharray 0.6s var(--ease)"
      />
    {/if}
  </svg>
  <div class="center">
    <strong>{center}</strong>
    <span class="weak small">{under}</span>
  </div>
</div>

<style>
  .ring {
    position: relative;
    flex: none;
  }
  .center {
    position: absolute;
    inset: 0;
    display: flex;
    flex-direction: column;
    align-items: center;
    justify-content: center;
  }
  strong {
    font-size: 19px;
    font-weight: 600;
  }
</style>
