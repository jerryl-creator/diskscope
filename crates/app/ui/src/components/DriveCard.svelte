<script lang="ts">
  // One drive: usage ring, health, partitions and shortcuts.
  import type { Drive } from '../lib/api';
  import { app, usage, type Tab } from '../lib/state.svelte';
  import { fillColor, human, partColor, statusColor } from '../lib/format';
  import { t, tf } from '../lib/i18n';
  import Icon from './Icon.svelte';
  import LayoutBar from './LayoutBar.svelte';
  import Ring from './Ring.svelte';

  let { drive, index, showName = true }: { drive: Drive; index: number; showName?: boolean } = $props();
  const u = $derived(usage(drive));
  const frac = $derived(u.cap > 0 ? u.used / u.cap : null);
  const h = $derived(app.health[drive.name]);

  function go(tab: Tab) {
    app.pickDrive(index);
    app.tab = tab;
  }
</script>

<div class="card">
  <div class="top">
    <Ring {frac} color={fillColor(frac ?? 0)} center={frac == null ? '—' : `${Math.round(frac * 100)}%`} under={frac == null ? t('not mounted') : t('used')} />
    <div class="facts">
      {#if showName}
        <div class="line">
          <strong class="name">{drive.name}</strong>
          {#if drive.is_system}<span class="pill" style:--c="var(--accent)">{t('system')}</span>{/if}
          {#if drive.removable}<span class="pill"><Icon name="USB" size={12} /> {t('removable')}</span>{/if}
        </div>
        <div>{drive.model}</div>
      {/if}
      <div class="weak small">{tf('{} · {} · {} B sectors', human(drive.size), drive.kind, drive.logical_sector)}</div>
      {#if u.cap > 0}<div class="weak small">{tf('{} free of {}', human(u.cap - u.used), human(u.cap))}</div>{/if}
      <div>
        {#if typeof h === 'object'}
          <span class="pill" style:--c={statusColor(h.status)}>
            <Icon name={h.status === 'good' ? 'SHIELD_CHECK' : h.status === 'warning' ? 'WARNING' : 'X_CIRCLE'} size={12} />
            {h.status_text}{#if h.temperature_c != null}&nbsp;· {h.temperature_c}°C{/if}
          </span>
        {:else if h}
          <span class="pill"><Icon name="LOCK_SIMPLE" size={12} /> {t('health needs admin')}</span>
        {:else}
          <span class="pill">{t('reading health…')}</span>
        {/if}
      </div>
    </div>
  </div>

  <LayoutBar {drive} />

  <ul>
    {#each drive.partitions as p}
      <li>
        <i class="sw" style:background={partColor(p.fs)}></i>
        <span>{p.name}</span>
        <span class="weak">{p.fs ?? '-'} · {human(p.size)}</span>
        {#if p.mount}<span class="weak">{p.mount}{#if p.fs_free != null}&nbsp;· {tf('{} free', human(p.fs_free))}{/if}</span>{/if}
      </li>
    {/each}
  </ul>

  <div class="actions">
    <button onclick={() => go('space')}><Icon name="CHART_PIE_SLICE" /> {t('Usage')}</button>
    <button onclick={() => go('health')}><Icon name="HEARTBEAT" /> {t('Health')}</button>
    <button onclick={() => go('tests')}><Icon name="GRID_FOUR" /> {t('Surface')}</button>
    <button onclick={() => go('partitions')}><Icon name="SQUARES_FOUR" /> {t('Partitions')}</button>
  </div>
</div>

<style>
  .card {
    display: flex;
    flex-direction: column;
    gap: 16px;
  }
  .top {
    display: flex;
    gap: 18px;
    align-items: center;
  }
  .facts {
    display: flex;
    flex-direction: column;
    gap: 3px;
    min-width: 0;
  }
  .line {
    display: flex;
    gap: 8px;
    align-items: center;
  }
  .name {
    font-size: 17px;
  }
  ul {
    list-style: none;
    margin: 0;
    padding: 0;
    display: flex;
    flex-direction: column;
    gap: 5px;
    font-size: 12.5px;
  }
  li {
    display: flex;
    gap: 8px;
    align-items: center;
  }
  .sw {
    width: 10px;
    height: 10px;
    border-radius: 3px;
  }
  .actions {
    display: flex;
    gap: 8px;
    flex-wrap: wrap;
  }
</style>
