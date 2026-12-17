<script lang="ts">
  import type { Drive } from '../lib/api';
  import { app, usage } from '../lib/state.svelte';
  import { human, thousands } from '../lib/format';
  import { t, tf } from '../lib/i18n';
  import Icon from '../components/Icon.svelte';
  import DriveCard from '../components/DriveCard.svelte';

  let { drive, index }: { drive: Drive; index: number } = $props();
  const u = $derived(usage(drive));
  const h = $derived(app.health[drive.name]);
  const hh = $derived(typeof h === 'object' ? h : null);
  const tiles = $derived([
    ['CHART_PIE_SLICE', t('Free space'), u.cap > 0 ? tf('{} of {}', human(u.cap - u.used), human(u.cap)) : t('Not mounted')],
    ['HEARTBEAT', t('Health'), hh ? hh.status_text : h ? t('Health needs admin') : t('Reading health…')],
    ['THERMOMETER', t('Temperature'), hh?.temperature_c != null ? `${hh.temperature_c} °C` : '—'],
    ['CLOCK', t('Powered on'), hh?.power_on_hours != null ? tf('{} hours', thousands(hh.power_on_hours)) : '—'],
  ]);
</script>

<div class="tiles">
  {#each tiles as [icon, label, value]}
    <div class="card tile">
      <span class="weak small"><Icon name={icon} size={13} /> {label}</span>
      <strong>{value}</strong>
    </div>
  {/each}
</div>

{#if hh && hh.notes.length}
  <div class="card notes">
    {#each hh.notes as n}<p><Icon name="WARNING" color="#e8a317" /> {n}</p>{/each}
  </div>
{/if}

<DriveCard {drive} {index} showName={false} />

<style>
  .tiles {
    display: grid;
    grid-template-columns: repeat(auto-fit, minmax(190px, 1fr));
    gap: 14px;
    margin-bottom: 16px;
  }
  .tile {
    display: flex;
    flex-direction: column;
    gap: 4px;
    padding: 14px 16px;
  }
  .tile strong {
    font-size: 20px;
    font-weight: 600;
  }
  .notes {
    margin-bottom: 16px;
  }
  .notes p {
    margin: 4px 0;
  }
</style>
