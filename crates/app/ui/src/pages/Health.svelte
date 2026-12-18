<script lang="ts">
  import { healthApi, type Attribute, type MapRow, type Drive, type HistoryData, type Identity, type StorageMap } from '../lib/api';
  import { app } from '../lib/state.svelte';
  import { human, partColor, statusColor, thousands, GREEN, RED, YELLOW } from '../lib/format';
  import { t, tf } from '../lib/i18n';
  import Icon from '../components/Icon.svelte';
  import Callout from '../components/Callout.svelte';
  import AdminButton from '../components/AdminButton.svelte';
  import LineChart from '../components/LineChart.svelte';

  let { drive }: { drive: Drive } = $props();
  // Which part shows is picked in the page bar (SMART, History…).
  const sub = $derived(app.subOf('health'));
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
  /** Shows a SMART attribute in the inspector. */
  function inspectAttr(a: Attribute) {
    const c = a.failing ? RED : a.watch && a.raw > 0 ? YELLOW : GREEN;
    app.inspect = {
      icon: 'HEARTBEAT',
      title: a.name,
      sub: `ID ${a.id}`,
      color: c,
      frac: a.current <= 255 ? Math.min(a.current, 100) / 100 : undefined,
      notes: a.failing
        ? [[RED, t('Below its failure threshold: the drive itself says this is failing.')]]
        : a.watch && a.raw > 0
          ? [[YELLOW, t('A counter worth watching: it should stay at zero.')]]
          : [],
      facts: [
        [t('Value'), String(a.current)],
        [t('Worst'), String(a.worst)],
        [t('Threshold'), a.threshold != null ? String(a.threshold) : '—'],
        [t('Raw'), String(a.raw)],
      ],
    };
  }

  /** Shows a row of the storage map in the inspector. */
  function inspectRow(r: MapRow) {
    const c = r.kind === 'free' ? 'var(--weak)' : partColor(r.fs === 'unknown' ? '' : r.fs);
    app.inspect = {
      icon: r.kind === 'free' ? 'PLUS' : 'SQUARES_FOUR',
      title: r.title,
      sub: `${r.kind === 'free' ? t('free space') : r.fs} · ${human(r.size)}`,
      color: c,
      notes: [...r.notes.map((n) => [YELLOW, n] as [string, string]), ...(r.kind === 'partition' ? [[alignColor(r.align), r.align_text] as [string, string]] : [])],
      facts: [
        [t('Start'), human(r.start)],
        [t('Size'), human(r.size)],
        ...(r.label ? ([[t('Label'), r.label]] as [string, string][]) : []),
        ...(r.mount ? ([[t('Mounted at'), r.mount]] as [string, string][]) : []),
        ...r.facts.map((f, i) => [i === 0 ? t('Details') : '', f] as [string, string]),
        ...r.stack.map((f) => ['↳', f.trim()] as [string, string]),
      ],
    };
  }

  const levelIcon = (l: string) => (l === 'good' ? 'SHIELD_CHECK' : l === 'warning' ? 'WARNING' : 'X_CIRCLE');
  const shownInTiles = (k: string) => (k === t('Temperature') && hh?.temperature_c != null) || (k === t('Power-on hours') && hh?.power_on_hours != null);
  const alignColor = (a: string) => (a === 'misaligned' ? RED : a === 'physical' ? YELLOW : 'var(--weak)');
</script>

{#if sub === 'smart'}
  {#if !h}
    <div class="empty"><span class="spin"></span>{t('Reading health…')}</div>
  {:else if typeof h === 'string'}
    {@const normal = h.includes('normal')}
    <Callout color={normal ? 'var(--accent)' : YELLOW} icon={normal ? 'INFO' : 'LOCK_SIMPLE'} title={normal ? t('No SMART data from this drive') : t('SMART data not available')} body={h}>
      {#if !normal}<AdminButton />{/if}
    </Callout>
  {:else}
    {@const life = h.life_used != null ? Math.max(0, 100 - h.life_used) : null}
    <section class="verdict" style:--c={statusColor(h.status)}>
      <span class="badge"><Icon name={levelIcon(h.status)} size={30} color="var(--c)" /></span>
      <div class="grow">
        <h2>{h.status_text}</h2>
        <p>{h.notes.length ? h.notes.join(' ') : t('No problems reported.')}{life != null ? tf(' {l}% life left.', life) : ''}</p>
        {#if life != null}<div class="progress"><div style:width="{life}%" style:--c="var(--c)"></div></div>{/if}
      </div>
      <button onclick={again}><Icon name="ARROW_CLOCKWISE" /> {t('Read again')}</button>
    </section>

    {#if hist?.alerts.length}
      {@const a = hist.alerts[0]}
      <button class="trend" style:--c={statusColor(a.level)} onclick={() => (app.subs.health = 'history')}>
        <Icon name={levelIcon(a.level)} color="var(--c)" />
        <span class="grow">{tf('{icon}  Trend: {}', '', a.text).trim()}</span>
        <span class="weak small">{hist.alerts.length > 1 ? tf('History (+{more} more)', hist.alerts.length - 1) : t('History')}</span>
        <Icon name="CARET_RIGHT" size={12} color="var(--weak)" />
      </button>
    {/if}

    <div class="tiles">
      {#if h.temperature_c != null}<div class="tile"><span class="label">{t('Temperature')}</span><span class="value">{h.temperature_c} °C</span></div>{/if}
      {#if h.power_on_hours != null}<div class="tile"><span class="label">{t('Powered on')}</span><span class="value">{thousands(h.power_on_hours)} h</span></div>{/if}
      {#if h.written != null}<div class="tile"><span class="label">{t('Written')}</span><span class="value">{human(h.written)}</span></div>{/if}
      {#if h.spare != null}<div class="tile"><span class="label">{t('Spare')}</span><span class="value">{h.spare}%</span></div>{/if}
    </div>

    {#if h.facts.filter(([k]) => !shownInTiles(k)).length}
      <div class="card facts">
        <dl>
          {#each h.facts.filter(([k]) => !shownInTiles(k)) as [k, v]}
            <dt>{k}</dt>
            <dd>{v}</dd>
          {/each}
        </dl>
      </div>
    {/if}

    {#if h.attributes.length}
      <section class="section">
        <div class="section-head"><h2>{t('Attributes')}</h2></div>
        <div class="card flush">
          <table class="data">
            <thead><tr><th class="num">ID</th><th>{t('Attribute')}</th><th class="num">{t('Value')}</th><th class="num">{t('Worst')}</th><th class="num">{t('Threshold')}</th><th class="num">{t('Raw')}</th></tr></thead>
            <tbody>
              {#each h.attributes as a}
                {@const c = a.failing ? RED : a.watch && a.raw > 0 ? YELLOW : undefined}
                <tr class="pick" class:picked={app.inspect?.title === a.name} style:color={c} onclick={() => inspectAttr(a)}>
                  <td class="num weak">{a.id}</td>
                  <td>{#if c}<span class="dot" style:--c={c}></span>&nbsp;{/if}{a.name}</td>
                  <td class="num">{a.current}</td><td class="num">{a.worst}</td><td class="num">{a.threshold ?? '—'}</td><td class="num mono">{a.raw}</td>
                </tr>
              {/each}
            </tbody>
          </table>
        </div>
      </section>
    {/if}
  {/if}
{:else if sub === 'history'}
  {#if hist}
    <section class="section">
      <div class="section-head">
        <div class="grow">
          <h2>{hist.summary}</h2>
          <p>{t('A reading is saved each time health is read here, at most once an hour unless something changed. Reading SMART needs administrator rights.')}</p>
        </div>
        <button onclick={again}><Icon name="ARROW_CLOCKWISE" /> {t('Read again')}</button>
      </div>
      {#if hist.count >= 2 && !hist.alerts.length}<Callout color={GREEN} icon="SHIELD_CHECK" title={t('No worrying trends: error counters are flat.')} />{/if}
      {#each hist.alerts as a}<Callout color={statusColor(a.level)} icon={levelIcon(a.level)} title={a.text} />{/each}
    </section>

    {#if hist.series.length}
      <div class="card chart">
        <div class="row">
          <span class="label">{t('Show')}</span>
          <div class="chips">
            {#each hist.series as s, i}<button class="chip" class:on={metric === i} onclick={() => (metric = i)}>{s.label}</button>{/each}
          </div>
        </div>
        <LineChart series={hist.series[metric]} />
      </div>
    {/if}

    <div class="cols">
      {#if hist.latest.length}
        <section class="section">
          <div class="section-head"><h2>{t('Latest readings')}</h2></div>
          <div class="card flush">
            <table class="data">
              <thead><tr><th>{t('When (UTC)')}</th><th>{t('Status')}</th><th class="num">{t('Temperature')}</th><th class="num">{t('Power-on hours')}</th></tr></thead>
              <tbody>
                {#each hist.latest as r}
                  <tr><td>{r.when}</td><td style:color={statusColor(r.status)}>{r.status_text}</td><td class="num">{r.temp != null ? `${r.temp} °C` : '—'}</td><td class="num">{r.hours ?? '—'}</td></tr>
                {/each}
              </tbody>
            </table>
          </div>
        </section>
      {/if}
      <section class="section">
        <div class="section-head"><h2>{t('Automatic checks')}</h2></div>
        <div class="card stack auto">
          <div class="row nowrap">
            <Icon name="CLOCK_COUNTER_CLOCKWISE" size={22} color={hist.auto_on ? GREEN : 'var(--weak)'} />
            <span class="weak">{hist.auto_text}</span>
          </div>
          {#if app.info?.elevated}
            <div><button class={hist.auto_on ? '' : 'primary'} onclick={() => auto(!hist!.auto_on)}>{hist.auto_on ? t('Turn off') : t('Turn on daily checks')}</button></div>
          {:else}
            <p class="weak small">{t('Turning this on or off needs administrator rights.')}</p>
            <div><AdminButton /></div>
          {/if}
          {#if autoMsg}<p style:color={autoMsg[0] ? GREEN : YELLOW}>{autoMsg[1]}</p>{/if}
        </div>
      </section>
    </div>
  {:else}
    <div class="empty"><span class="spin"></span></div>
  {/if}
{:else if sub === 'info'}
  {#if ident == null}
    <div class="empty"><span class="spin"></span>{t('Reading drive details…')}</div>
  {:else if typeof ident === 'string'}
    <Callout color={RED} icon="X_CIRCLE" title={ident} />
  {:else}
    {#each ident.notes as n}<Callout color={YELLOW} icon="INFO" title={n} />{/each}
    <div class="grid">
      {#each ident.sections as s}
        <section class="card">
          <h3 class="label">{s.title}</h3>
          <dl class="two">
            {#each s.facts as [k, v]}<dt>{k}</dt><dd>{v}</dd>{/each}
          </dl>
        </section>
      {/each}
    </div>
  {/if}
{:else if map == null}
  <div class="empty"><span class="spin"></span>{t('Reading the partition table…')}</div>
{:else if typeof map === 'string'}
  <Callout color={RED} icon="X_CIRCLE" title={map} />
{:else}
  {@const m = map}
  <section class="card mapcard">
    <div class="row">
      <span class="pill" style:--c="var(--accent)">{tf('{} table', m.style)}</span>
      {#if m.disk_id}<span class="weak small mono">{tf('disk ID {id}', m.disk_id)}</span>{/if}
      {#if m.unallocated >= 16 << 20}<span class="pill">{tf('{} unallocated', human(m.unallocated))}</span>{/if}
      <span class="grow"></span>
      <button class="small" onclick={again}><Icon name="ARROW_CLOCKWISE" /> {t('Read again')}</button>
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
  </section>
  {#each m.warnings as w}<Callout color={YELLOW} icon="WARNING" title={w.split(': ')[0]} body={w.split(': ').slice(1).join(': ')} />{/each}
  {#if !m.detailed}
    <Callout icon="LOCK_SIMPLE" title={t('Showing only what the system lists')} body={tf('Filesystem details need admin ({}).', app.info?.elevate_hint ?? '')}><AdminButton /></Callout>
  {/if}
  <div class="rows">
    {#each m.rows as r}
      {@const c = r.kind === 'free' ? 'var(--track)' : partColor(r.fs === 'unknown' ? '' : r.fs)}
      <button class="prow" class:picked={app.inspect?.title === r.title} style:--c={c} onclick={() => inspectRow(r)}>
        <div class="row">
          <strong>{r.title}</strong>
          <span class="weak">{human(r.size)}</span>
          {#if r.kind !== 'free'}<span class="pill" style:--c={c}>{r.fs}</span>{/if}
          {#if r.label}<span>"{r.label}"</span>{/if}
          <span class="grow"></span>
          {#if r.kind === 'partition'}<span class="pill" style:--c={alignColor(r.align)}>{r.align_text}</span>{/if}
          {#if r.mount}<span class="pill" style:--c="var(--accent)"><Icon name="FOLDER_OPEN" size={12} /> {r.mount}</span>{/if}
        </div>
        {#if r.facts.length}<p class="weak small">{r.facts.join(' · ')}</p>{/if}
        {#each r.stack as s}<p class="small">↳ {s.trim()}</p>{/each}
        {#each r.notes as n}<p class="small" style:color={YELLOW}><Icon name="WARNING" size={12} /> {n}</p>{/each}
      </button>
    {/each}
  </div>
  {#if m.suspicious}<p class="weak small">{t('Something looks missing or damaged: a scan only reads the disk.')}</p>{/if}
{/if}

<style>
  .empty {
    flex-direction: row;
    justify-content: center;
    gap: 10px;
  }
  .verdict {
    display: flex;
    gap: 18px;
    align-items: center;
    padding: 20px 22px;
    border-radius: var(--radius-lg);
    border: 1px solid color-mix(in srgb, var(--c) 35%, transparent);
    background: color-mix(in srgb, var(--c) 8%, var(--card));
    margin-bottom: 12px;
  }
  .badge {
    width: 56px;
    height: 56px;
    border-radius: 16px;
    display: grid;
    place-items: center;
    background: color-mix(in srgb, var(--c) 16%, transparent);
    flex: none;
  }
  .verdict h2 {
    font-size: var(--fs-xl);
    font-weight: 650;
    color: var(--c);
  }
  .verdict .progress {
    margin-top: 10px;
    max-width: 420px;
    height: 6px;
  }
  .trend {
    width: 100%;
    justify-content: flex-start;
    background: color-mix(in srgb, var(--c) 7%, var(--card));
    border-color: color-mix(in srgb, var(--c) 35%, transparent);
    margin-bottom: 12px;
    padding: 10px 14px;
    white-space: normal;
    text-align: left;
  }
  .tiles {
    margin-bottom: 12px;
  }
  .facts {
    margin-bottom: 18px;
  }
  dl {
    display: grid;
    grid-template-columns: max-content 1fr max-content 1fr;
    gap: 8px 24px;
    margin: 0;
  }
  dl.two {
    grid-template-columns: max-content 1fr;
    margin-top: 10px;
  }
  dt {
    color: var(--weak);
  }
  dd {
    margin: 0;
    font-weight: 500;
    word-break: break-word;
  }
  .chart {
    margin-bottom: 18px;
    display: flex;
    flex-direction: column;
    gap: 12px;
  }
  .cols {
    display: grid;
    grid-template-columns: minmax(0, 1.4fr) minmax(260px, 1fr);
    gap: 20px;
    align-items: start;
  }
  @container (max-width: 760px) {
    .cols {
      grid-template-columns: 1fr;
    }
  }
  .grid {
    display: grid;
    grid-template-columns: repeat(auto-fill, minmax(400px, 1fr));
    gap: 14px;
  }
  .mapcard {
    margin-bottom: 12px;
  }
  .mapbar {
    display: flex;
    gap: 3px;
    height: 34px;
    margin-top: 14px;
  }
  .seg {
    flex-basis: 0;
    min-width: 6px;
    border-radius: 7px;
    background: var(--c);
    display: flex;
    align-items: center;
    justify-content: center;
    overflow: hidden;
    color: #0b0b0b;
    font-size: var(--fs-xs);
    font-weight: 500;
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
  .rows {
    display: flex;
    flex-direction: column;
    gap: 8px;
    margin: 4px 0 12px;
  }
  .prow {
    display: block;
    width: 100%;
    text-align: left;
    white-space: normal;
    background: var(--card);
    border: 1px solid var(--line);
    border-left: 4px solid var(--c);
    border-radius: var(--radius);
    padding: 10px 14px;
  }
  .prow p {
    margin-top: 4px;
  }
  .prow:hover {
    background: var(--card);
    border-color: color-mix(in srgb, var(--accent) 40%, transparent);
    border-left-color: var(--c);
  }
  .prow.picked {
    background: color-mix(in srgb, var(--accent) 9%, var(--card));
  }
</style>
