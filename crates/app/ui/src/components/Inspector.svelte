<script lang="ts">
  // The right pane: details of what is selected on the page. On Space it is
  // the folder or file picked in the map; with nothing picked, the drive.
  import { app, usage } from '../lib/state.svelte';
  import { space } from '../lib/space.svelte';
  import { fillColor, human, partColor, statusColor, thousands } from '../lib/format';
  import { t, tf } from '../lib/i18n';
  import Icon from './Icon.svelte';
  import Details from './Details.svelte';

  const onSpace = $derived(app.place === 'folders' || (app.place === 'drive' && app.tab === 'space'));
  const d = $derived(app.drive);
  const h = $derived(d ? app.health[d.name] : undefined);
  const hh = $derived(typeof h === 'object' ? h : null);
  const u = $derived(d ? usage(d) : { used: 0, cap: 0 });
  const it = $derived(app.inspect);
</script>

<aside class="inspector">
  <div class="top">
    <span class="label">{t('Details')}</span>
    {#if it && !onSpace}<button class="plain" title={t('Close')} onclick={() => (app.inspect = null)}><Icon name="X" size={13} /></button>{/if}
  </div>
  <div class="body scroll">
    {#if onSpace}
      {#if space.folder}
        <Details folder={space.folder} />
      {:else}
        <p class="weak small">{t('Pick a folder and press Scan to see what fills it.')}</p>
      {/if}
    {:else if it}
      <div class="title" style:--c={it.color ?? 'var(--accent)'}>
        <span class="badge"><Icon name={it.icon} size={20} color="var(--c)" /></span>
        <div class="grow">
          <h2>{it.title}</h2>
          {#if it.sub}<p class="weak small">{it.sub}</p>{/if}
        </div>
      </div>
      {#if it.frac != null}<div class="progress"><div style:width="{it.frac * 100}%" style:--c={it.color ?? 'var(--accent)'}></div></div>{/if}
      {#each it.notes ?? [] as [c, n]}<p class="note small" style:--c={c}>{n}</p>{/each}
      <dl>
        {#each it.facts as [k, v]}<dt>{k}</dt><dd>{v}</dd>{/each}
      </dl>
      {#if it.actions?.length}
        <div class="acts">
          {#each it.actions as a}
            <button class:danger={a.danger} onclick={a.run}><Icon name={a.icon} /> {a.label}</button>
          {/each}
        </div>
      {/if}
    {:else if d && app.place === 'drive'}
      <div class="title" style:--c={hh ? statusColor(hh.status) : 'var(--weak)'}>
        <span class="badge"><Icon name={d.removable ? 'USB' : 'HARD_DRIVE'} size={20} color="var(--c)" /></span>
        <div class="grow">
          <h2>{d.model.trim() || d.name}</h2>
          <p class="small" style:color="var(--c)">{hh ? hh.status_text : h ? t('Health needs admin') : t('Reading health…')}</p>
        </div>
      </div>
      {#if u.cap > 0}
        <div class="stack-s">
          <div class="row nowrap small"><span class="grow">{t('Used')}</span><strong>{Math.round((u.used / u.cap) * 100)}%</strong></div>
          <div class="progress"><div style:width="{(u.used / u.cap) * 100}%" style:--c={fillColor(u.used / u.cap)}></div></div>
          <span class="weak xsmall">{tf('{} free of {}', human(u.cap - u.used), human(u.cap))}</span>
        </div>
      {/if}
      {#each hh?.notes ?? [] as n}<p class="note small" style:--c="var(--yellow)">{n}</p>{/each}
      <dl>
        <dt>{t('Device')}</dt><dd class="mono">{d.path}</dd>
        <dt>{t('Size')}</dt><dd>{human(d.size)}</dd>
        <dt>{t('Type')}</dt><dd>{d.kind}</dd>
        {#if d.bus}<dt>{t('Connection')}</dt><dd>{d.bus}</dd>{/if}
        {#if d.serial}<dt>{t('Serial')}</dt><dd class="mono">{d.serial}</dd>{/if}
        <dt>{t('Sector size')}</dt><dd>{d.logical_sector === d.physical_sector ? `${d.logical_sector} B` : `${d.logical_sector} / ${d.physical_sector} B`}</dd>
        {#if hh?.temperature_c != null}<dt>{t('Temperature')}</dt><dd>{hh.temperature_c} °C</dd>{/if}
        {#if hh?.power_on_hours != null}<dt>{t('Powered on')}</dt><dd>{tf('{} hours', thousands(hh.power_on_hours))}</dd>{/if}
        {#if hh?.life_used != null}<dt>{t('Life used')}</dt><dd>{hh.life_used}%</dd>{/if}
        {#if hh?.written != null}<dt>{t('Written')}</dt><dd>{human(hh.written)}</dd>{/if}
      </dl>
      {#if d.partitions.length}
        <span class="label">{t('Partitions')}</span>
        <div class="parts">
          {#each d.partitions as p}
            <div class="part">
              <i style:background={partColor(p.fs)}></i>
              <span class="grow ell">{p.mount && p.mount !== '[swap]' ? p.mount : p.name}</span>
              <span class="weak xsmall">{p.fs ?? '—'} · {human(p.size)}</span>
            </div>
          {/each}
        </div>
      {/if}
      <p class="weak xsmall hint">{t('Select a row on the page to see its details here.')}</p>
    {:else}
      <p class="weak small">{t('Select a drive on the left.')}</p>
    {/if}
  </div>
</aside>

<style>
  .inspector {
    width: 300px;
    flex: none;
    display: flex;
    flex-direction: column;
    background: var(--pane);
    border-left: 1px solid var(--line);
    min-height: 0;
  }
  .top {
    display: flex;
    align-items: center;
    justify-content: space-between;
    height: 41px;
    padding: 0 14px;
    border-bottom: 1px solid var(--line);
    flex: none;
  }
  .body {
    flex: 1;
    min-height: 0;
    padding: 14px;
    display: flex;
    flex-direction: column;
    gap: 12px;
  }
  /* The Space details panel brings its own card; flatten it here. */
  .body :global(aside.card) {
    width: auto;
    padding: 0;
    border: none;
    background: none;
    overflow: visible;
  }
  .title {
    display: flex;
    gap: 11px;
    align-items: center;
  }
  .badge {
    width: 38px;
    height: 38px;
    border-radius: 9px;
    display: grid;
    place-items: center;
    background: color-mix(in srgb, var(--c) 15%, transparent);
    flex: none;
  }
  h2 {
    font-size: var(--fs);
    font-weight: 650;
    word-break: break-word;
  }
  .progress {
    height: 6px;
  }
  .stack-s {
    display: flex;
    flex-direction: column;
    gap: 5px;
  }
  .note {
    color: var(--c);
    padding: 7px 10px;
    border-radius: var(--radius);
    background: color-mix(in srgb, var(--c) 10%, transparent);
  }
  dl {
    display: grid;
    grid-template-columns: max-content 1fr;
    gap: 6px 12px;
    margin: 0;
    font-size: var(--fs-sm);
  }
  dt {
    color: var(--weak);
  }
  dd {
    margin: 0;
    text-align: right;
    word-break: break-word;
  }
  .acts {
    display: flex;
    flex-direction: column;
    gap: 6px;
  }
  .acts button {
    justify-content: flex-start;
  }
  .danger {
    color: var(--red);
  }
  .parts {
    display: flex;
    flex-direction: column;
    gap: 5px;
    margin-top: -6px;
  }
  .part {
    display: flex;
    align-items: center;
    gap: 8px;
    font-size: var(--fs-sm);
  }
  .part i {
    width: 9px;
    height: 9px;
    border-radius: 3px;
    flex: none;
  }
  .hint {
    margin-top: 6px;
  }
</style>
