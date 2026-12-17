<script lang="ts">
  import { healthApi, type Drive, type HistoryData, type Identity, type StorageMap } from '../lib/api';
  import { app } from '../lib/state.svelte';
  import { human, partColor, statusColor, thousands, GREEN, RED, YELLOW } from '../lib/format';
  import { t, tf } from '../lib/i18n';
  import Icon from '../components/Icon.svelte';
  import Segmented from '../components/Segmented.svelte';
  import Callout from '../components/Callout.svelte';
  import AdminButton from '../components/AdminButton.svelte';
  import LineChart from '../components/LineChart.svelte';

  let { drive }: { drive: Drive } = $props();
  type Sub = 'smart' | 'history' | 'info' | 'map';
  // Debug builds (DISKSIGHT_DEMO=history|info|map) open a sub-page for screenshots.
  const demo = app.info?.demo ?? '';
  let sub = $state<Sub>((['history', 'info', 'map'].includes(demo) ? demo : app.takeSub(['smart', 'history', 'info', 'map'] as const, 'smart')) as Sub);
  let hist = $state<HistoryData | null>(null);
  let metric = $state(0);
  let ident = $state<Identity | string | null>(null);
  let map = $state<StorageMap | string | null>(null);
  let autoMsg = $state<[boolean, string] | null>(null);

  const h = $derived(app.health[drive.name]);
  const hh = $derived(typeof h === 'object' ? h : null);

  async function loadHistory() {
    hist = await healthApi.history(drive.name).catch(() => null);
    // Start on what an alert is about, else the first value.
    const i = hist?.series.findIndex((s) => hist!.alerts.some((a) => a.text.startsWith(s.label))) ?? -1;
    metric = Math.max(i, 0);
  }
  $effect(() => {
    void drive.name;
    void h;
    loadHistory();
  });
  $effect(() => {
    if (sub === 'info' && ident == null) healthApi.identity(drive.name).then((r) => (ident = r), (e) => (ident = String(e)));
    if (sub === 'map' && map == null) healthApi.storageMap(drive.name).then((r) => (map = r), (e) => (map = String(e)));
  });

  function again() {
    ident = null;
    map = null;
    app.loadHealth(drive.name, true);
  }
  async function auto(on: boolean) {
    try {
      autoMsg = [true, await healthApi.setAutoCheck(on)];
    } catch (e) {
      autoMsg = [false, String(e)];
    }
    loadHistory();
  }
  const levelIcon = (l: string) => (l === 'good' ? 'SHIELD_CHECK' : l === 'warning' ? 'WARNING' : 'X_CIRCLE');
  const shownInTiles = (k: string) => (k === t('Temperature') && hh?.temperature_c != null) || (k === t('Power-on hours') && hh?.power_on_hours != null);
  const alignColor = (a: string) => (a === 'misaligned' ? RED : a === 'physical' ? YELLOW : 'var(--weak)');
</script>

<p class="weak intro">{t('What the drive reports about itself, and how it is laid out. Read-only.')}</p>
<div class="top">
  <Segmented
    bind:value={sub}
    items={[
      ['smart', 'HEARTBEAT', 'SMART'],
      ['history', 'CHART_LINE_UP', 'History'],
      ['info', 'IDENTIFICATION_CARD', 'Drive info'],
      ['map', 'TREE_STRUCTURE', 'Storage map'],
    ]}
  />
  <button onclick={again}><Icon name="ARROW_CLOCKWISE" /> {t('Read again')}</button>
</div>

{#if sub === 'smart'}
  {#if !h}
    <p class="weak">{t('Reading health…')}</p>
  {:else if typeof h === 'string'}
    {@const normal = h.includes('normal')}
    <Callout color={normal ? 'var(--accent)' : YELLOW} icon={normal ? 'INFO' : 'LOCK_SIMPLE'} title={normal ? t('No SMART data from this drive') : t('SMART data not available')} body={h}>
      {#if !normal}<AdminButton />{/if}
    </Callout>
  {:else}
    {@const life = h.life_used != null ? Math.max(0, 100 - h.life_used) : null}
    <div class="card hero" style:--c={statusColor(h.status)}>
      <Icon name={levelIcon(h.status)} size={38} color={statusColor(h.status)} />
      <div>
        <h2 style:color={statusColor(h.status)}>{h.status_text}</h2>
        <p>{h.notes.length ? h.notes.join(' ') : t('No problems reported.')}{life != null ? tf(' {l}% life left.', life) : ''}</p>
      </div>
      {#if life != null}
        <div class="life"><div style:width="{life}%" style:background={statusColor(h.status)}></div></div>
      {/if}
    </div>

    <div class="tiles">
      {#if h.temperature_c != null}<div class="card tile"><span class="weak small"><Icon name="THERMOMETER" /> {t('Temperature')}</span><strong>{h.temperature_c} °C</strong></div>{/if}
      {#if h.power_on_hours != null}<div class="card tile"><span class="weak small"><Icon name="CLOCK" /> {t('Powered on')}</span><strong>{thousands(h.power_on_hours)} h</strong></div>{/if}
      {#if h.written != null}<div class="card tile"><span class="weak small"><Icon name="PENCIL_SIMPLE" /> {t('Written')}</span><strong>{human(h.written)}</strong></div>{/if}
      {#if h.spare != null}<div class="card tile"><span class="weak small"><Icon name="LIFEBUOY" /> {t('Spare')}</span><strong>{h.spare}%</strong></div>{/if}
    </div>

    <div class="card">
      {#if hist?.alerts.length}
        {@const a = hist.alerts[0]}
        <p class="trend" style:color={statusColor(a.level)}>
          <Icon name={levelIcon(a.level)} /> <span>{tf('{icon}  Trend: {}', '', a.text).trim()}</span>
          <button class="plain link" onclick={() => (sub = 'history')}>{hist.alerts.length > 1 ? tf('History (+{more} more)', hist.alerts.length - 1) : t('History')}</button>
        </p>
      {/if}
      <dl>
        {#each h.facts.filter(([k]) => !shownInTiles(k)) as [k, v]}
          <dt>{k}</dt>
          <dd>{v}</dd>
        {/each}
      </dl>
    </div>

    {#if h.attributes.length}
      <div class="card">
        <h3>{t('Attributes')}</h3>
        <table>
          <thead><tr><th>ID</th><th>{t('Attribute')}</th><th>{t('Value')}</th><th>{t('Worst')}</th><th>{t('Threshold')}</th><th>{t('Raw')}</th></tr></thead>
          <tbody>
            {#each h.attributes as a}
              <tr style:color={a.failing ? RED : a.watch && a.raw > 0 ? YELLOW : undefined}>
                <td>{a.id}</td><td>{a.name}</td><td>{a.current}</td><td>{a.worst}</td><td>{a.threshold ?? '-'}</td><td>{a.raw}</td>
              </tr>
            {/each}
          </tbody>
        </table>
      </div>
    {/if}
  {/if}
{:else if sub === 'history'}
  {#if hist}
    <div class="card">
      <p class="row"><Icon name="CHART_LINE_UP" size={20} color="var(--accent)" /> <strong>{hist.summary}</strong></p>
      <p class="weak small">{t('A reading is saved each time health is read here, at most once an hour unless something changed. Reading SMART needs administrator rights.')}</p>
      {#if hist.count >= 2 && !hist.alerts.length}<p style:color={GREEN}><Icon name="SHIELD_CHECK" /> {t('No worrying trends: error counters are flat.')}</p>{/if}
      {#each hist.alerts as a}<p style:color={statusColor(a.level)}><Icon name={levelIcon(a.level)} /> {a.text}</p>{/each}
    </div>

    <div class="card">
      <p class="row"><Icon name="CLOCK_COUNTER_CLOCKWISE" size={18} color={hist.auto_on ? GREEN : 'var(--weak)'} /> <strong>{t('Automatic checks')}</strong></p>
      <p class="weak">{hist.auto_text}</p>
      {#if app.info?.elevated}
        <button onclick={() => auto(!hist!.auto_on)}>{hist.auto_on ? t('Turn off') : t('Turn on daily checks')}</button>
      {:else}
        <p class="weak small">{t('Turning this on or off needs administrator rights.')}</p>
        <AdminButton />
      {/if}
      {#if autoMsg}<p style:color={autoMsg[0] ? GREEN : YELLOW}>{autoMsg[1]}</p>{/if}
    </div>

    {#if hist.series.length}
      <div class="card">
        <div class="row">
          <span class="weak">{t('Show')}</span>
          <select bind:value={metric}>
            {#each hist.series as s, i}<option value={i}>{s.label}</option>{/each}
          </select>
        </div>
        <LineChart series={hist.series[metric]} />
      </div>
    {/if}

    {#if hist.latest.length}
      <div class="card">
        <h3>{t('Latest readings')}</h3>
        <table>
          <thead><tr><th>{t('When (UTC)')}</th><th>{t('Status')}</th><th>{t('Temperature')}</th><th>{t('Power-on hours')}</th></tr></thead>
          <tbody>
            {#each hist.latest as r}
              <tr><td>{r.when}</td><td style:color={statusColor(r.status)}>{r.status_text}</td><td>{r.temp != null ? `${r.temp} °C` : '-'}</td><td>{r.hours ?? '-'}</td></tr>
            {/each}
          </tbody>
        </table>
      </div>
    {/if}
  {/if}
{:else if sub === 'info'}
  {#if ident == null}
    <p class="weak">{t('Reading drive details…')}</p>
  {:else if typeof ident === 'string'}
    <p class="err">{ident}</p>
  {:else}
    {#each ident.notes as n}<Callout color={YELLOW} icon="INFO" title={n} />{/each}
    <div class="grid">
      {#each ident.sections as s}
        <div class="card">
          <h3>{s.title}</h3>
          <dl>
            {#each s.facts as [k, v]}<dt>{k}</dt><dd>{v}</dd>{/each}
          </dl>
        </div>
      {/each}
    </div>
  {/if}
{:else if map == null}
  <p class="weak">{t('Reading the partition table…')}</p>
{:else if typeof map === 'string'}
  <p class="err">{map}</p>
{:else}
  {@const m = map}
  <div class="card">
    <div class="row">
      <span class="pill" style:--c="var(--accent)">{tf('{} table', m.style)}</span>
      {#if m.disk_id}<span class="weak small">{tf('disk ID {id}', m.disk_id)}</span>{/if}
      {#if m.unallocated >= 16 << 20}<span class="pill">{tf('{} unallocated', human(m.unallocated))}</span>{/if}
    </div>
    <div class="mapbar">
      {#each m.rows as r}
        <div
          class="seg"
          class:free={r.kind === 'free'}
          style:flex-grow={Math.max(r.size, m.size * 0.012)}
          style:--c={partColor(r.fs === 'unknown' ? '' : r.fs)}
          title="{r.title}\n{r.fs} · {human(r.size)}"
        >
          <span>{r.kind === 'free' ? '' : r.mount && r.mount !== '[swap]' ? r.mount : r.fs}</span>
        </div>
      {/each}
    </div>
    {#each m.warnings as w}<Callout color={YELLOW} icon="WARNING" title={w.split(': ')[0]} body={w.split(': ').slice(1).join(': ')} />{/each}
    {#if !m.detailed}
      <Callout icon="LOCK_SIMPLE" title={t('Showing only what the system lists')} body={tf('Filesystem details need admin ({}).', app.info?.elevate_hint ?? '')}><AdminButton /></Callout>
    {/if}
  </div>
  {#each m.rows as r}
    <div class="card prow">
      <div class="row">
        <i class="sw" style:background={r.kind === 'free' ? 'var(--track)' : partColor(r.fs === 'unknown' ? '' : r.fs)}></i>
        <strong>{r.title}</strong>
        <span>{human(r.size)}</span>
        {#if r.kind !== 'free'}<span style:color={partColor(r.fs === 'unknown' ? '' : r.fs)}>{r.fs}</span>{/if}
        {#if r.label}<span>"{r.label}"</span>{/if}
        <span class="grow"></span>
        {#if r.kind === 'partition'}<span class="pill" style:--c={alignColor(r.align)}>{r.align_text}</span>{/if}
        {#if r.mount}<span class="pill" style:--c="var(--accent)"><Icon name="FOLDER_OPEN" size={12} /> {r.mount}</span>{/if}
      </div>
      <p class="weak small">{r.facts.join(' · ')}</p>
      {#each r.stack as s}<p class="small">↳ {s.trim()}</p>{/each}
      {#each r.notes as n}<p class="small" style:color={YELLOW}><Icon name="WARNING" size={12} /> {n}</p>{/each}
    </div>
  {/each}
  {#if m.suspicious}<p class="weak small">{t('Something looks missing or damaged: a scan only reads the disk.')}</p>{/if}
{/if}

<style>
  .intro {
    margin: 0 0 12px;
  }
  .top {
    display: flex;
    justify-content: space-between;
    margin-bottom: 14px;
    gap: 10px;
  }
  .card {
    margin-bottom: 14px;
  }
  .hero {
    display: flex;
    gap: 16px;
    align-items: center;
    flex-wrap: wrap;
    background: color-mix(in srgb, var(--c) 10%, var(--card));
  }
  .hero h2 {
    margin: 0;
    font-size: 22px;
  }
  .hero p {
    margin: 2px 0 0;
  }
  .life {
    flex-basis: 100%;
    height: 6px;
    border-radius: 3px;
    background: var(--track);
    overflow: hidden;
  }
  .life div {
    height: 100%;
  }
  .tiles {
    display: grid;
    grid-template-columns: repeat(auto-fit, minmax(170px, 1fr));
    gap: 14px;
  }
  .tile {
    display: flex;
    flex-direction: column;
    gap: 4px;
    padding: 14px 16px;
  }
  .tile strong {
    font-size: 20px;
  }
  dl {
    display: grid;
    grid-template-columns: max-content 1fr max-content 1fr;
    gap: 8px 24px;
    margin: 0;
  }
  .grid dl {
    grid-template-columns: max-content 1fr;
  }
  dt {
    color: var(--weak);
  }
  dd {
    margin: 0;
    font-weight: 600;
    word-break: break-word;
  }
  h3 {
    margin: 0 0 10px;
    font-size: 15px;
  }
  table {
    width: 100%;
    border-collapse: collapse;
    font-size: 13px;
  }
  th {
    text-align: left;
    color: var(--weak);
    font-weight: 600;
    padding: 4px 8px;
  }
  td {
    padding: 5px 8px;
    border-top: 1px solid color-mix(in srgb, var(--border) 50%, transparent);
  }
  .row {
    display: flex;
    gap: 10px;
    align-items: center;
    flex-wrap: wrap;
    margin: 0 0 6px;
  }
  .grow {
    flex: 1;
  }
  .trend {
    display: flex;
    gap: 8px;
    align-items: center;
  }
  .link {
    color: var(--accent);
    text-decoration: underline;
  }
  .grid {
    display: grid;
    grid-template-columns: repeat(auto-fill, minmax(420px, 1fr));
    gap: 14px;
  }
  .mapbar {
    display: flex;
    gap: 3px;
    height: 26px;
    margin: 10px 0;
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
    color: #0b0b0b;
    font-size: 12px;
  }
  .seg span {
    white-space: nowrap;
    overflow: hidden;
    text-overflow: ellipsis;
    padding: 0 6px;
  }
  .seg.free {
    background: none;
    border: 1px dashed var(--border);
  }
  .sw {
    width: 12px;
    height: 12px;
    border-radius: 3px;
  }
  .prow p {
    margin: 4px 0 0;
  }
  .err {
    color: #ef4b4b;
  }
  select {
    font: inherit;
    color: var(--text);
    background-color: var(--card);
    border: 1px solid var(--border);
    border-radius: 10px;
    padding: 6px 10px;
  }
</style>
