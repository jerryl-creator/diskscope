<script lang="ts">
  import { onMount } from 'svelte';
  // One drive at a glance: how full, how healthy, how it is laid out, and
  // the usual next steps.
  import type { Drive, Partition } from '../lib/api';
  import { app, usage } from '../lib/state.svelte';
  import { fillColor, human, partColor, statusColor, YELLOW } from '../lib/format';
  import { t, tf } from '../lib/i18n';
  import Icon from '../components/Icon.svelte';
  import Ring from '../components/Ring.svelte';
  import LayoutBar from '../components/LayoutBar.svelte';

  let { drive }: { drive: Drive; index: number } = $props();
  const u = $derived(usage(drive));
  const frac = $derived(u.cap > 0 ? u.used / u.cap : null);
  const h = $derived(app.health[drive.name]);
  const hh = $derived(typeof h === 'object' ? h : null);
  const healthIcon = $derived(hh ? (hh.status === 'good' ? 'SHIELD_CHECK' : hh.status === 'warning' ? 'WARNING' : 'X_CIRCLE') : 'LOCK_SIMPLE');

  /** Shows a partition in the inspector. */
  function inspect(p: Partition) {
    const used = p.fs_total != null && p.fs_free != null ? (p.fs_total - p.fs_free) / Math.max(p.fs_total, 1) : undefined;
    const mounted = p.mount && p.mount !== '[swap]' ? p.mount : null;
    app.inspect = {
      icon: 'SQUARES_FOUR',
      title: p.name,
      sub: `${p.fs ?? t('unknown filesystem')} · ${human(p.size)}`,
      color: partColor(p.fs),
      frac: used,
      facts: [
        [t('Device'), p.path],
        [t('Filesystem'), p.fs ?? '—'],
        [t('Size'), human(p.size)],
        [t('Start'), human(p.start)],
        [t('Mounted at'), p.mount ?? '—'],
        ...(p.fs_total != null && p.fs_free != null ? ([[t('Free space'), tf('{} free of {}', human(p.fs_free), human(p.fs_total))]] as [string, string][]) : []),
      ],
      actions: [
        ...(mounted ? [{ icon: 'CHART_PIE_SLICE', label: t('See what uses the space'), run: () => app.go('space') }] : []),
        { icon: 'TREE_STRUCTURE', label: t('Storage map'), run: () => app.go('health/map') },
        { icon: 'SQUARES_FOUR', label: t('Partitions'), run: () => app.go('partitions') },
      ],
    };
  }

  // Debug screenshots: DISKSIGHT_DEMO=inspect selects the largest partition.
  onMount(() => {
    if (app.info?.demo === 'inspect' && drive.partitions.length) inspect([...drive.partitions].sort((a, b) => b.size - a.size)[0]);
  });

  const actions: [string, string, string, string][] = [
    ['space', 'CHART_PIE_SLICE', 'See what uses the space', 'Largest folders first, and what is safe to clean up.'],
    ['health/smart', 'HEARTBEAT', 'Check its health', 'What the drive reports about itself, and how that changed.'],
    ['tests/surface', 'GRID_FOUR', 'Scan for bad sectors', 'Reads every sector and maps the slow and unreadable ones. Read-only.'],
    ['recover/assistant', 'LIFEBUOY', 'Get data back', 'Answer a few questions and get the safest steps for your situation.'],
  ];
</script>

<section class="hero card">
  <Ring size={136} {frac} color={fillColor(frac ?? 0)} center={frac == null ? '—' : `${Math.round(frac * 100)}%`} under={frac == null ? t('not mounted') : t('used')} />
  <div class="facts">
    <div>
      <span class="label">{t('Free space')}</span>
      {#if u.cap > 0}
        <p class="big">{human(u.cap - u.used)} <span class="weak">{tf('free of {}', human(u.cap))}</span></p>
      {:else}
        <p class="big weak">{t('Not mounted')}</p>
      {/if}
    </div>
    <div class="health" style:--c={hh ? statusColor(hh.status) : 'var(--weak)'}>
      <Icon name={healthIcon} size={18} color="var(--c)" />
      <div>
        <strong>{hh ? hh.status_text : h ? t('Health needs admin') : t('Reading health…')}</strong>
        {#if hh?.notes.length}<div class="weak small">{hh.notes[0]}</div>{/if}
      </div>
    </div>
    <div class="layout">
      <LayoutBar {drive} height={30} />
      <div class="legend">
        {#each drive.partitions as p}
          <span><i style:background={partColor(p.fs)}></i>{p.mount && p.mount !== '[swap]' ? p.mount : p.name} <span class="weak">{human(p.size)}</span></span>
        {/each}
        {#if !drive.partitions.length}<span class="weak">{t('No partitions')}</span>{/if}
      </div>
    </div>
  </div>
</section>

{#if hh && hh.notes.length > 1}
  <div class="notes">
    {#each hh.notes.slice(1) as n}<p class="small"><Icon name="WARNING" size={14} color={YELLOW} /> {n}</p>{/each}
  </div>
{/if}

<div class="cols">
  <section class="section">
    <div class="section-head"><h2>{t('Partitions')}</h2><button class="ghost small" onclick={() => app.go('partitions')}>{t('Open')} <Icon name="ARROW_RIGHT" size={12} /></button></div>
    <div class="card flush">
      <table class="data">
        <thead><tr><th>{t('Name')}</th><th>{t('Filesystem')}</th><th class="num">{t('Size')}</th><th>{t('Mounted at')}</th><th>{t('Used')}</th></tr></thead>
        <tbody>
          {#each drive.partitions as p}
            {@const used = p.fs_total != null && p.fs_free != null ? (p.fs_total - p.fs_free) / Math.max(p.fs_total, 1) : null}
            <tr class="pick" class:picked={app.inspect?.title === p.name} onclick={() => inspect(p)}>
              <td><span class="row nowrap"><i class="sw" style:background={partColor(p.fs)}></i>{p.name}</span></td>
              <td>{p.fs ?? '—'}</td>
              <td class="num">{human(p.size)}</td>
              <td class="weak ell">{p.mount ?? '—'}</td>
              <td class="use">
                {#if used != null}
                  <div class="progress"><div style:width="{used * 100}%" style:--c={fillColor(used)}></div></div>
                  <span class="weak xsmall">{tf('{} free', human(p.fs_free ?? 0))}</span>
                {:else}<span class="weak">—</span>{/if}
              </td>
            </tr>
          {:else}
            <tr><td colspan="5" class="weak">{t('No partitions')}</td></tr>
          {/each}
        </tbody>
      </table>
    </div>
  </section>

  <section class="section">
    <div class="section-head"><h2>{t('Next steps')}</h2></div>
    <div class="acts">
      {#each actions as [page, icon, title, body]}
        <button class="act" onclick={() => app.go(page)}>
          <span class="ico"><Icon name={icon} size={20} color="var(--accent)" /></span>
          <span class="grow">
            <strong>{t(title)}</strong>
            <span class="weak small">{t(body)}</span>
          </span>
          <Icon name="CARET_RIGHT" size={14} color="var(--weak)" />
        </button>
      {/each}
    </div>
  </section>
</div>

<style>
  .hero {
    display: flex;
    gap: 28px;
    align-items: center;
    padding: 20px 22px;
    margin-bottom: 18px;
  }
  .facts {
    flex: 1;
    min-width: 0;
    display: flex;
    flex-direction: column;
    gap: 14px;
  }
  .big {
    font-size: var(--fs-2xl);
    font-weight: 650;
    line-height: 1.2;
  }
  .big .weak {
    font-size: var(--fs-lg);
    font-weight: 500;
  }
  .health {
    display: flex;
    gap: 10px;
    align-items: flex-start;
    padding: 10px 12px;
    border-radius: var(--radius);
    background: color-mix(in srgb, var(--c) 10%, transparent);
  }
  .health strong {
    color: var(--c);
  }
  .layout {
    display: flex;
    flex-direction: column;
    gap: 8px;
  }
  .notes {
    display: flex;
    flex-direction: column;
    gap: 4px;
    margin-bottom: 14px;
  }
  .cols {
    display: grid;
    grid-template-columns: minmax(0, 1.5fr) minmax(280px, 1fr);
    gap: 22px;
  }
  @container (max-width: 760px) {
    .cols {
      grid-template-columns: 1fr;
    }
  }
  .sw {
    width: 10px;
    height: 10px;
    border-radius: 3px;
    flex: none;
  }
  .use {
    width: 140px;
  }
  .use .progress {
    height: 5px;
    margin-bottom: 2px;
  }
  .acts {
    display: flex;
    flex-direction: column;
    gap: 8px;
  }
  .act {
    background: var(--card);
    justify-content: flex-start;
    text-align: left;
    gap: 14px;
    padding: 12px 14px;
    white-space: normal;
    border-radius: var(--radius);
  }
  .act:hover {
    border-color: color-mix(in srgb, var(--accent) 45%, transparent);
    background: var(--card);
  }
  .act .grow {
    display: flex;
    flex-direction: column;
  }
  .ico {
    width: 38px;
    height: 38px;
    border-radius: 10px;
    background: var(--accent-soft);
    display: grid;
    place-items: center;
    flex: none;
  }
</style>
