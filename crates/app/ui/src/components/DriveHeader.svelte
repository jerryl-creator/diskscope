<script lang="ts">
  import { app, title, type Tab } from '../lib/state.svelte';
  import type { Drive } from '../lib/api';
  import { human, statusColor } from '../lib/format';
  import { t } from '../lib/i18n';
  import Icon from './Icon.svelte';

  let { drive }: { drive: Drive } = $props();
  const tabs: [Tab, string, string][] = [
    ['overview', 'HOUSE', 'Overview'],
    ['space', 'CHART_PIE_SLICE', 'Space'],
    ['health', 'HEARTBEAT', 'Health'],
    ['tests', 'GAUGE', 'Tests'],
    ['partitions', 'SQUARES_FOUR', 'Partitions'],
    ['recover', 'LIFEBUOY', 'Recover'],
  ];
  const h = $derived(app.health[drive.name]);
</script>

<header>
  <div class="who">
    <Icon name={drive.removable ? 'USB' : 'HARD_DRIVE'} size={34} color="var(--accent)" />
    <div>
      <div class="line">
        <h1>{title(drive)}</h1>
        {#if typeof h === 'object'}
          <span class="pill" style:--c={statusColor(h.status)}>{h.status_text}</span>
        {:else if h}
          <span class="pill"><Icon name="LOCK_SIMPLE" size={12} /> {t('Health needs admin')}</span>
        {:else}
          <span class="pill">{t('Reading health…')}</span>
        {/if}
        {#if drive.is_system}<span class="pill" style:--c="var(--accent)">{t('system')}</span>{/if}
      </div>
      <div class="weak">{drive.name} · {human(drive.size)} · {drive.kind}</div>
    </div>
  </div>
  <div class="tabs" role="tablist">
    {#each tabs as [id, icon, label]}
      <button role="tab" aria-selected={app.tab === id} class:on={app.tab === id} onclick={() => (app.tab = id)}>
        <Icon name={icon} size={15} />
        {t(label)}
      </button>
    {/each}
  </div>
</header>

<style>
  header {
    display: flex;
    flex-direction: column;
    gap: 16px;
    padding-bottom: 16px;
    border-bottom: 1px solid color-mix(in srgb, var(--border) 70%, transparent);
    margin-bottom: 20px;
  }
  .who {
    display: flex;
    gap: 14px;
    align-items: center;
  }
  .line {
    display: flex;
    align-items: center;
    gap: 8px;
  }
  h1 {
    font-size: 22px;
    font-weight: 600;
    margin: 0;
  }
  .tabs {
    display: flex;
    gap: 6px;
    flex-wrap: wrap;
  }
  .tabs button {
    border-radius: 999px;
    padding: 7px 14px;
    background: transparent;
  }
  .tabs button:hover {
    background: var(--track);
  }
  .tabs button.on {
    background: var(--accent-soft);
    border-color: color-mix(in srgb, var(--accent) 50%, transparent);
    color: var(--accent);
  }
</style>
