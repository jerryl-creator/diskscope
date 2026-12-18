<script lang="ts">
  // A drive's partitions to scale, with free gaps.
  import type { Drive } from '../lib/api';
  import { human, partColor } from '../lib/format';
  import { t } from '../lib/i18n';

  let { drive, height = 24 }: { drive: Drive; height?: number } = $props();

  interface Seg {
    start: number;
    len: number;
    color: string | null;
    label: string;
    tip: string;
  }

  const segs = $derived.by(() => {
    const out: Seg[] = [];
    const min = Math.max(drive.size / 200, 16 * 1024 * 1024);
    let at = 0;
    const parts = [...drive.partitions].sort((a, b) => a.start - b.start);
    for (const p of parts) {
      if (p.start - at >= min) out.push({ start: at, len: p.start - at, color: null, label: '', tip: `${t('Free space')}: ${human(p.start - at)}` });
      const mount = p.mount && p.mount !== '[swap]' ? p.mount : '';
      out.push({
        start: p.start,
        len: p.size,
        color: partColor(p.fs),
        label: mount || p.fs || '',
        tip: `${p.name}\n${p.fs ?? t('unknown filesystem')} · ${human(p.size)}${mount ? `\n${mount}` : ''}`,
      });
      at = Math.max(at, p.start + p.size);
    }
    if (drive.size - at >= min) out.push({ start: at, len: drive.size - at, color: null, label: '', tip: `${t('Free space')}: ${human(drive.size - at)}` });
    return out;
  });
</script>

<div class="bar" style:height="{height}px">
  {#each segs as s}
    <div class="seg" class:free={!s.color} style:flex-grow={Math.max(s.len, drive.size * 0.012)} style:--c={s.color} title={s.tip}>
      <span>{s.label}</span>
    </div>
  {/each}
</div>

<style>
  .bar {
    display: flex;
    gap: 3px;
  }
  .seg {
    flex-basis: 0;
    min-width: 6px;
    border-radius: 6px;
    background: var(--c);
    display: flex;
    align-items: center;
    justify-content: center;
    overflow: hidden;
    font-size: 12px;
    color: #0b0b0b;
    font-weight: 500;
    transition: filter 0.15s;
  }
  .seg:hover {
    filter: brightness(1.12);
  }
  .seg.free {
    background: none;
    border: 1px dashed var(--border);
  }
  span {
    white-space: nowrap;
    overflow: hidden;
    text-overflow: ellipsis;
    padding: 0 6px;
  }
</style>
