<script lang="ts">
  // One drive on the All drives page: how full, how healthy, its layout.
  // Clicking it opens the drive.
  import type { Drive } from '../lib/api';
  import { app, title, usage } from '../lib/state.svelte';
  import { fillColor, human, statusColor } from '../lib/format';
  import { t, tf } from '../lib/i18n';
  import Icon from './Icon.svelte';
  import LayoutBar from './LayoutBar.svelte';
  import Ring from './Ring.svelte';

  let { drive, index }: { drive: Drive; index: number } = $props();
  const u = $derived(usage(drive));
  const frac = $derived(u.cap > 0 ? u.used / u.cap : null);
  const h = $derived(app.health[drive.name]);

  function open() {
    app.pickDrive(index);
    app.tab = 'overview';
  }
</script>

<button class="card dc" onclick={open}>
  <div class="top">
    <Ring size={84} {frac} color={fillColor(frac ?? 0)} center={frac == null ? '—' : `${Math.round(frac * 100)}%`} under={frac == null ? '' : t('used')} />
    <div class="facts">
      <div class="row nowrap">
        <Icon name={drive.removable ? 'USB' : 'HARD_DRIVE'} size={16} color="var(--weak)" />
        <strong class="ell">{title(drive)}</strong>
      </div>
      <span class="weak small ell">{drive.name} · {human(drive.size)} · {drive.kind}</span>
      <div class="row">
        {#if typeof h === 'object'}
          <span class="pill" style:--c={statusColor(h.status)}><span class="dot" style:--c={statusColor(h.status)}></span>{h.status_text}{#if h.temperature_c != null}&nbsp;· {h.temperature_c}°C{/if}</span>
        {:else if h}
          <span class="pill"><Icon name="LOCK_SIMPLE" size={11} /> {t('Health needs admin')}</span>
        {:else}
          <span class="pill">{t('Reading health…')}</span>
        {/if}
        {#if drive.is_system}<span class="pill" style:--c="var(--accent)">{t('system')}</span>{/if}
        {#if drive.removable}<span class="pill">{t('removable')}</span>{/if}
      </div>
    </div>
  </div>
  <LayoutBar {drive} height={20} />
  <div class="foot weak small">
    <span>{u.cap > 0 ? tf('{} free of {}', human(u.cap - u.used), human(u.cap)) : t('Not mounted')}</span>
    <span class="open">{t('Open')} <Icon name="ARROW_RIGHT" size={12} /></span>
  </div>
</button>

<style>
  .dc {
    display: flex;
    flex-direction: column;
    align-items: stretch;
    text-align: left;
    gap: 14px;
    white-space: normal;
    cursor: pointer;
  }
  .dc:hover {
    background: var(--card);
    border-color: color-mix(in srgb, var(--accent) 45%, transparent);
  }
  .dc:hover .open {
    color: var(--accent);
  }
  .top {
    display: flex;
    gap: 16px;
    align-items: center;
  }
  .facts {
    display: flex;
    flex-direction: column;
    gap: 5px;
    min-width: 0;
  }
  .foot {
    display: flex;
    justify-content: space-between;
  }
  .open {
    display: inline-flex;
    gap: 4px;
    align-items: center;
  }
</style>
