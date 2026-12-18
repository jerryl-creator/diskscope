<script lang="ts">
  import { poller, changed, latest } from '../lib/poll';
  import { onDestroy } from 'svelte';
  import { testsApi, type BenchView, type Drive, type PlanView, type SurfaceView, type VerifyView, type Vol } from '../lib/api';
  import { app } from '../lib/state.svelte';
  import { GREEN, RED, YELLOW, statusColor } from '../lib/format';
  import { t, tf } from '../lib/i18n';
  import Icon from '../components/Icon.svelte';
  import Callout from '../components/Callout.svelte';
  import Repair from '../components/Repair.svelte';
  import AdminButton from '../components/AdminButton.svelte';
  import PlanText from '../components/PlanText.svelte';
  import BlockMap from '../components/BlockMap.svelte';
  import VolPicker from '../components/VolPicker.svelte';

  let { drive }: { drive: Drive } = $props();
  const demo = app.info?.demo ?? '';
  // Which test shows is picked in the page bar.
  const sub = $derived(app.subOf('tests'));

  // ---- shared
  let vols = $state<Vol[]>([]);
  let error = $state<string | null>(null);
  let squares = $state(600);
  let vSquares = $state(600);

  // ---- surface
  let surf = $state<SurfaceView | null>(null);
  const SURF = ['var(--track)', GREEN, '#8fc96b', YELLOW, '#e87a3c', RED];

  // ---- speed
  const SIZES = ['256 MiB', '1 GiB', '4 GiB', '16 GiB'];
  let bVol = $state(0), bCustom = $state(''), bSize = $state(1);
  let bPlan = $state<PlanView | null>(null);
  let bench = $state<BenchView | null>(null);

  // ---- verify
  let vVol = $state(0), vCustom = $state(''), vAmount = $state(''), vKeep = $state(false);
  let vPlan = $state<PlanView | null>(null);
  let ver = $state<VerifyView | null>(null);
  const VER = ['var(--track)', '#608fd8', GREEN, RED, '#b02020', '#b02020'];

  const dirOf = (sel: number, custom: string) => (custom.trim() ? custom.trim() : vols[sel]?.path ?? '');
  const bRunning = $derived(!!bench && !bench.finished);
  const vRunning = $derived(!!ver && !ver.finished);

  async function loadVols() {
    vols = await testsApi.volumes();
    // Start on a volume of this drive.
    const i = Math.max(0, vols.findIndex((v) => v.disk === drive.name));
    bVol = vVol = i;
  }
  loadVols().then(() => {
    if ((demo === 'speed' || demo === 'verify') && app.info?.start_path) {
      bCustom = vCustom = app.info.start_path;
      if (demo === 'verify') vAmount = '64M';
      setTimeout(() => (demo === 'speed' ? startBench() : startVerify()), 300);
    }
    if ((demo === 'surface' || demo === 'repair') && drive.name === 'test0') testsApi.surfaceStart(drive.name).catch(() => {});
  });

  // Dry runs follow the choices (debounced: the folder is typed).
  let bTimer: ReturnType<typeof setTimeout>;
  const bLatest = latest(), vLatest = latest();
  $effect(() => {
    const dir = dirOf(bVol, bCustom), size = bSize;
    clearTimeout(bTimer);
    if (!dir) {
      bLatest(Promise.resolve(null), () => {});
      return void (bPlan = null);
    }
    bTimer = setTimeout(() => bLatest(testsApi.benchPlan(dir, size), (p) => (bPlan = p)), 250);
  });
  let vTimer: ReturnType<typeof setTimeout>;
  $effect(() => {
    const dir = dirOf(vVol, vCustom), amount = vAmount, disk = vCustom.trim() ? null : vols[vVol]?.disk ?? null;
    void app.health;
    clearTimeout(vTimer);
    if (!dir) {
      vLatest(Promise.resolve(null), () => {});
      return void (vPlan = null);
    }
    vTimer = setTimeout(() => vLatest(testsApi.verifyPlan(dir, amount, disk), (p) => (vPlan = p)), 250);
  });

  async function poll() {
    const [s, b, v] = await Promise.all([testsApi.surfaceStatus(squares), testsApi.benchStatus(), testsApi.verifyStatus(vSquares)]);
    surf = changed(surf, s);
    bench = changed(bench, b);
    ver = changed(ver, v);
  }
  onDestroy(poller(poll, () => [surf, bench, ver].some((j) => j && !j.finished), 500));

  async function run(f: () => Promise<void>) {
    error = null;
    try {
      await f();
    } catch (e) {
      error = String(e);
    }
    poll();
  }
  const startSurface = () => run(() => testsApi.surfaceStart(drive.name));
  const startBench = () => run(() => testsApi.benchStart(dirOf(bVol, bCustom), bSize));
  const startVerify = () => run(() => testsApi.verifyStart(dirOf(vVol, vCustom), vAmount, vCustom.trim() ? null : vols[vVol]?.disk ?? null, vKeep));

  const surfHere = $derived(surf && surf.disk === drive.name ? surf : null);
  const surfElsewhere = $derived(surf && surf.disk !== drive.name && !surf.finished ? surf : null);
  const stateColor = (s: string) => (s === 'clean' ? GREEN : s === 'errors' ? RED : s === 'stopped' ? YELLOW : 'var(--text)');
</script>

{#if error}<Callout color={RED} icon="X_CIRCLE" title={t('Could not start')} body={error} />{/if}

{#if sub === 'surface'}
  <section class="setup card">
    <div class="intro">
      <h2>{t('Surface scan (read-only)')}</h2>
      <p class="weak small">{t('Reads the whole disk and maps how fast each part answers, so weak or failing areas show up. Every 1 MiB block is read and timed; failed blocks are re-read per sector. Nothing is written.')}</p>
    </div>
    <div class="go">
      {#if surfElsewhere}
        <p class="small" style:color={YELLOW}>{tf('A surface scan of {} is running. One scan at a time.', surfElsewhere.disk)}</p>
      {:else if surfHere && !surfHere.finished}
        <button onclick={() => testsApi.surfaceStop()}><Icon name="STOP" /> {t('Stop')}</button>
      {:else}
        <button class="primary" onclick={startSurface}><Icon name="PLAY" /> {t('Start scan')}</button>
        {#if app.info?.elevated === false}<span class="weak xsmall">{t('Reading a whole disk needs administrator rights.')}</span><AdminButton />{/if}
      {/if}
    </div>
  </section>

  {#if surfHere}
    {@const s = surfHere}
    <section class="card result">
      {#if s.error}
        <Callout color={RED} icon="X_CIRCLE" title={t('The scan failed')} body={s.error} />
      {:else}
        <div class="row">
          <strong style:color={stateColor(s.state)}>{s.state_text}</strong>
          <span class="weak small grow">{s.line}</span>
          <strong>{Math.round(s.fraction * 100)}%</strong>
        </div>
        <div class="progress"><div style:width="{s.fraction * 100}%" style:--c={stateColor(s.state) === 'var(--text)' ? 'var(--accent)' : stateColor(s.state)}></div></div>
        <div class="map"><BlockMap cells={s.cells} colors={SURF} bind:squares /></div>
        <div class="legend">
          <span class="weak">{s.square}</span>
          {#each s.legend as [label, n], i}<span><i style:background={SURF[i + 1]}></i>{label} <span class="weak">{n}</span></span>{/each}
        </div>
        {#if s.bad_count}
          <Callout color={RED} icon="WARNING" title={tf('{} unreadable sector(s)', s.bad_count)} body={tf('LBA {}{}', s.bad_first.join(', '), s.bad_count > s.bad_first.length ? ', …' : '')} />
        {/if}
      {/if}
    </section>
    <Repair disk={drive.name} scan={s} />
  {/if}
{:else if sub === 'speed'}
  <section class="setup card">
    <div class="intro">
      <h2>{t('Speed')}</h2>
      <p class="weak small">{t('Measures how fast the drive reads and writes, with a temporary test file. It runs sequential and random reads and writes, bypassing the system cache. Only the test file is written; it is deleted at the end.')}</p>
    </div>
    <div class="opts">
      <VolPicker {vols} bind:sel={bVol} bind:custom={bCustom} disabled={bRunning} />
      <div class="form">
        <span class="label-cell">{t('Test file size')}</span>
        <div class="chips">
          {#each SIZES as l, i}<button class="chip" class:on={bSize === i} disabled={bRunning} onclick={() => (bSize = i)}>{l}</button>{/each}
        </div>
        <span></span><span class="weak xsmall">{t("larger shows when an SSD's fast cache runs out")}</span>
      </div>
      {#if !bRunning && bPlan}<PlanText text={bPlan.text} />{/if}
    </div>
    <div class="go">
      {#if bRunning}
        <button onclick={() => testsApi.benchStop()}><Icon name="STOP" /> {t('Stop')}</button>
      {:else}
        <button class="primary" disabled={!bPlan?.ok} onclick={startBench}><Icon name="PLAY" /> {t('Start speed test')}</button>
      {/if}
    </div>
  </section>

  {#if bench}
    {@const b = bench}
    <section class="card result">
      {#if b.error}<Callout color={RED} icon="X_CIRCLE" title={t('The test failed')} body={b.error} />{/if}
      <div class="row">
        <strong>{b.phase}</strong>
        {#if b.cached}<span class="small" style:color={YELLOW}>{t('· this filesystem does not allow bypassing the cache: read results may be too high')}</span>{/if}
      </div>
      {#if !b.finished}<div class="progress"><div style:width="{b.fraction * 100}%"></div></div>{/if}
      <div class="speeds">
        {#each b.rows as r}
          {@const max = Math.max(1, ...b.rows.map((x) => x.speed))}
          <span class="small">{r.name}</span>
          <div class="progress thick"><div style:width="{Math.max(1, (r.speed / max) * 100)}%" style:--c={r.write ? YELLOW : 'var(--accent)'}></div></div>
          <strong class="num">{r.speed_text}</strong>
          <span class="weak small">{r.extra}</span>
        {/each}
      </div>
      {#if b.curve.length >= 3}
        <span class="label">{t('Sequential write speed over the test file')}</span>
        <svg class="curve" viewBox="0 0 1000 110" preserveAspectRatio="none">
          <polyline fill="none" stroke={YELLOW} stroke-width="2" vector-effect="non-scaling-stroke" points={b.curve.map((v, i) => `${(i / (b.curve.length - 1)) * 1000},${110 - v * 110}`).join(' ')} />
        </svg>
        <p class="weak small">{b.curve_top}</p>
        {#if b.drop_note}<p class="weak small">{b.drop_note}</p>{/if}
      {/if}
    </section>
  {/if}
{:else}
  <section class="setup card">
    <div class="intro">
      <h2>{t('Fill & verify')}</h2>
      <p class="weak small">{t('Fills free space with test files, reads everything back and checks every byte. Catches fake-capacity USB sticks and SD cards, bad areas and data that changes after writing. Existing files are not touched; the test files are deleted at the end.')}</p>
    </div>
    <div class="opts">
      <VolPicker {vols} bind:sel={vVol} bind:custom={vCustom} disabled={vRunning} />
      <div class="form">
        <span class="label-cell">{t('Amount')}</span>
        <div class="row nowrap">
          <input type="text" class="amount" bind:value={vAmount} disabled={vRunning} placeholder={t('all free space')} />
          <span class="weak xsmall">{t('e.g. 8G; empty = all free space (a small safety margin is kept)')}</span>
        </div>
        <span></span>
        <label class="row nowrap small"><input type="checkbox" bind:checked={vKeep} disabled={vRunning} /> {t('Keep the test files afterwards (to check them again later)')}</label>
      </div>
      {#if !vRunning && vPlan}<PlanText text={vPlan.text} />{/if}
    </div>
    <div class="go">
      {#if vRunning}
        <button onclick={() => testsApi.verifyStop()}><Icon name="STOP" /> {t('Stop')}</button>
      {:else}
        <button class="primary" disabled={!vPlan?.ok} onclick={startVerify}><Icon name="PLAY" /> {t('Start fill & verify')}</button>
      {/if}
    </div>
  </section>

  {#if ver}
    {@const v = ver}
    <section class="card result">
      <div class="row">
        <strong>{v.phase}</strong>
        <span class="weak small grow">{v.line}</span>
        {#if !v.finished}<strong>{Math.round(v.fraction * 100)}%</strong>{/if}
      </div>
      {#if !v.finished}<div class="progress"><div style:width="{v.fraction * 100}%"></div></div>{/if}
      {#if v.error}<p style:color={YELLOW}>{v.error}</p>{/if}
      <div class="map"><BlockMap cells={v.cells} colors={VER} bind:squares={vSquares} rows={14} /></div>
      <div class="legend">
        <span class="weak">{v.square}</span>
        {#each v.legend as [c, label]}<span><i style:background={VER[c]}></i>{label}</span>{/each}
      </div>
      {#if v.verdict}<p class="verdict" style:--c={statusColor(v.level)}>{v.verdict}</p>{/if}
      {#if v.kept}<p class="weak small">{v.kept}</p>{/if}
    </section>
  {/if}
{/if}

<style>
  .setup {
    display: grid;
    grid-template-columns: minmax(0, 1fr) auto;
    gap: 14px 24px;
    margin-bottom: 14px;
  }
  .intro {
    display: flex;
    flex-direction: column;
    gap: 4px;
    max-width: 780px;
  }
  .intro h2 {
    font-size: var(--fs-lg);
    font-weight: 650;
  }
  .opts {
    grid-column: 1;
    display: flex;
    flex-direction: column;
    gap: 10px;
  }
  .go {
    grid-column: 2;
    grid-row: 1;
    display: flex;
    flex-direction: column;
    align-items: flex-end;
    gap: 6px;
    max-width: 260px;
    text-align: right;
  }
  .form {
    grid-template-columns: 90px minmax(0, 620px);
  }
  .amount {
    width: 120px;
  }
  .result {
    display: flex;
    flex-direction: column;
    gap: 12px;
    margin-bottom: 14px;
  }
  .result .progress {
    height: 6px;
  }
  .map {
    padding: 8px;
    border-radius: var(--radius);
    background: var(--bg);
    border: 1px solid var(--line);
  }
  .speeds {
    display: grid;
    grid-template-columns: 220px 1fr max-content max-content;
    gap: 10px 14px;
    align-items: center;
  }
  .speeds .progress.thick {
    height: 14px;
  }
  .curve {
    width: 100%;
    height: 110px;
    background: var(--bg);
    border: 1px solid var(--line);
    border-radius: var(--radius);
  }
  .verdict {
    font-weight: 650;
    white-space: pre-wrap;
    color: var(--c);
    padding: 10px 14px;
    border-radius: var(--radius);
    background: color-mix(in srgb, var(--c) 10%, transparent);
  }
</style>
