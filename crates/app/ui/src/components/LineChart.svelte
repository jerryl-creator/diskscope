<script lang="ts">
  // One value over time, with the nearest reading under the pointer.
  import type { Series } from '../lib/api';
  import { date } from '../lib/dates';
  import { human } from '../lib/format';
  import { t } from '../lib/i18n';

  let { series }: { series: Series } = $props();
  let w = $state(600);
  const H = 220;
  const L = 64, R = 14, T = 10, B = 26;
  let hover = $state<number | null>(null);

  const g = $derived.by(() => {
    const pts = series.points;
    if (!pts.length) return null;
    const t0 = pts[0][0], t1 = pts[pts.length - 1][0];
    let lo = Math.min(...pts.map((p) => p[1]));
    let hi = Math.max(...pts.map((p) => p[1]));
    if (series.from_zero) lo = Math.min(lo, 0);
    if (hi - lo < 1e-9) {
      hi = lo + 1;
      if (lo > 0) lo -= 1;
    }
    const pad = (hi - lo) * 0.08;
    lo = lo >= 0 ? Math.max(lo - pad, 0) : lo - pad;
    hi += pad;
    const pw = w - L - R, ph = H - T - B;
    const x = (tt: number) => (t1 === t0 ? L + pw / 2 : L + ((tt - t0) / (t1 - t0)) * pw);
    const y = (v: number) => T + ph - ((v - lo) / (hi - lo)) * ph;
    const xy = pts.map((p) => [x(p[0]), y(p[1])] as [number, number]);
    const grid = [0, 1, 2].map((k) => {
      const v = lo + ((hi - lo) * k) / 2;
      return { y: y(v), v };
    });
    return { t0, t1, xy, grid, pw, ph };
  });

  function move(e: MouseEvent) {
    if (!g) return;
    const r = (e.currentTarget as SVGElement).getBoundingClientRect();
    const mx = e.clientX - r.left;
    let best = 0;
    g.xy.forEach((p, i) => {
      if (Math.abs(p[0] - mx) < Math.abs(g.xy[best][0] - mx)) best = i;
    });
    hover = best;
  }
  const fmt = (v: number) =>
    series.unit === 'bytes' ? human(v) : series.unit === '°C' ? `${Math.round(v)} °C` : `${Math.round(v)}${series.unit}`;
</script>

<div class="chart" bind:clientWidth={w}>
  {#if !g}
    <p class="weak">{t('No values for this yet')}</p>
  {:else}
    <svg width={w} height={H} role="img" onmousemove={move} onmouseleave={() => (hover = null)}>
      <rect x={L} y={T} width={g.pw} height={g.ph} rx="6" fill="var(--bg)" />
      {#each g.grid as gl}
        <line x1={L} x2={w - R} y1={gl.y} y2={gl.y} stroke="var(--border)" />
        <text x={L - 8} y={gl.y} text-anchor="end" dominant-baseline="middle">{fmt(gl.v)}</text>
      {/each}
      <text x={L} y={H - 6}>{date(g.t0)}</text>
      {#if g.t1 !== g.t0}<text x={w - R} y={H - 6} text-anchor="end">{date(g.t1)}</text>{/if}
      <polyline points={g.xy.map((p) => p.join(',')).join(' ')} fill="none" stroke="var(--accent)" stroke-width="2" stroke-linejoin="round" />
      {#if g.xy.length <= 60}
        {#each g.xy as p}<circle cx={p[0]} cy={p[1]} r="3" fill="var(--accent)" />{/each}
      {/if}
      {#if hover != null}
        {@const p = g.xy[hover]}
        {@const pt = series.points[hover]}
        <line x1={p[0]} x2={p[0]} y1={T} y2={T + g.ph} stroke="var(--weak)" />
        <circle cx={p[0]} cy={p[1]} r="5" fill="none" stroke="var(--text)" stroke-width="2" />
        <text class="tip" x={p[0] + (p[0] > w / 2 ? -10 : 10)} y={p[1] - 10} text-anchor={p[0] > w / 2 ? 'end' : 'start'}>{pt[2]} · {date(pt[0])}</text>
      {/if}
    </svg>
  {/if}
</div>

<style>
  .chart {
    width: 100%;
  }
  text {
    fill: var(--weak);
    font-size: 11px;
  }
  .tip {
    fill: var(--text);
    font-size: 12px;
  }
</style>
