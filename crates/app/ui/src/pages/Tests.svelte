<script lang="ts">
  import { onDestroy } from 'svelte';
  import { testsApi, type BenchView, type Drive, type PlanView, type SurfaceView, type VerifyView, type Vol } from '../lib/api';
  import { app } from '../lib/state.svelte';
  import { GREEN, RED, YELLOW, statusColor } from '../lib/format';
  import { t, tf } from '../lib/i18n';
  import Icon from '../components/Icon.svelte';
  import Segmented from '../components/Segmented.svelte';
  import Callout from '../components/Callout.svelte';
  import Repair from '../components/Repair.svelte';
  import AdminButton from '../components/AdminButton.svelte';
  import PlanText from '../components/PlanText.svelte';
  import BlockMap from '../components/BlockMap.svelte';
  import VolPicker from '../components/VolPicker.svelte';

  let { drive }: { drive: Drive } = $props();
  type Sub = 'surface' | 'speed' | 'verify';
  const demo = app.info?.demo ?? '';
  let sub = $state<Sub>((['speed', 'verify'].includes(demo) ? demo : app.takeSub(['surface', 'speed', 'verify'] as const, 'surface')) as Sub);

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
  $effect(() => {
    const dir = dirOf(bVol, bCustom), size = bSize;
    clearTimeout(bTimer);
    if (!dir) return void (bPlan = null);
    bTimer = setTimeout(async () => (bPlan = await testsApi.benchPlan(dir, size)), 250);
  });
  let vTimer: ReturnType<typeof setTimeout>;
  $effect(() => {
    const dir = dirOf(vVol, vCustom), amount = vAmount, disk = vCustom.trim() ? null : vols[vVol]?.disk ?? null;
    void app.health;
    clearTimeout(vTimer);
    if (!dir) return void (vPlan = null);
    vTimer = setTimeout(async () => (vPlan = await testsApi.verifyPlan(dir, amount, disk)), 250);
  });

  async function poll() {
    [surf, bench, ver] = await Promise.all([testsApi.surfaceStatus(squares), testsApi.benchStatus(), testsApi.verifyStatus(vSquares)]);
  }
  poll();
  const timer = setInterval(poll, 500);
  onDestroy(() => clearInterval(timer));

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

<p class="weak intro">{t('Check how a drive reads, writes and performs.')}</p>
<div class="top">
  <Segmented
    bind:value={sub}
    items={[
      ['surface', 'GRID_FOUR', 'Surface scan (read-only)'],
      ['speed', 'LIGHTNING', 'Speed'],
      ['verify', 'SHIELD_CHECK', 'Fill & verify'],
    ]}
  />
</div>
{#if error}<Callout color={RED} icon="X_CIRCLE" title={t('Could not start')} body={error} />{/if}

{#if sub === 'surface'}
  <div class="card">
    <p class="weak">{t('Reads the whole disk and maps how fast each part answers, so weak or failing areas show up. Every 1 MiB block is read and timed; failed blocks are re-read per sector. Nothing is written.')}</p>
    {#if surfElsewhere}
      <p style:color={YELLOW}>{tf('A surface scan of {} is running. One scan at a time.', surfElsewhere.disk)}</p>
    {:else if surfHere && !surfHere.finished}
      <button onclick={() => testsApi.surfaceStop()}><Icon name="STOP" /> {t('Stop')}</button>
    {:else}
      <div class="row">
        <button class="primary" onclick={startSurface}><Icon name="PLAY" /> {t('Start scan')}</button>
        {#if app.info?.elevated === false}<span class="weak small">{t('Reading a whole disk needs administrator rights.')}</span><AdminButton />{/if}
      </div>
    {/if}
  </div>

  {#if surfHere}
    {@const s = surfHere}
    <div class="card">
      {#if s.error}
        <Callout color={RED} icon="X_CIRCLE" title={t('The scan failed')} body={s.error} />
      {:else}
        <p class="row"><strong style:color={stateColor(s.state)}>{s.state_text}</strong> <span class="weak">{s.line}</span></p>
        <div class="bar"><div style:width="{s.fraction * 100}%"></div><span>{Math.round(s.fraction * 100)}%</span></div>
        <BlockMap cells={s.cells} colors={SURF} bind:squares />
        <p class="legend">
          <span class="weak">{s.square}</span>
          {#each s.legend as [label, n], i}<span><i style:background={SURF[i + 1]}></i>{label} {n}</span>{/each}
        </p>
        {#if s.bad_count}
          <Callout color={RED} icon="WARNING" title={tf('{} unreadable sector(s)', s.bad_count)} body={tf('LBA {}{}', s.bad_first.join(', '), s.bad_count > s.bad_first.length ? ', …' : '')} />
        {/if}
      {/if}
    </div>
    <Repair disk={drive.name} scan={s} />
  {/if}
{:else if sub === 'speed'}
  <div class="card">
    <p class="weak">{t('Measures how fast the drive reads and writes, with a temporary test file. It runs sequential and random reads and writes, bypassing the system cache. Only the test file is written; it is deleted at the end.')}</p>
    <VolPicker {vols} bind:sel={bVol} bind:custom={bCustom} disabled={bRunning} />
    <div class="row">
      <span class="weak lbl">{t('Test file size')}</span>
      {#each SIZES as l, i}<button class:on={bSize === i} disabled={bRunning} onclick={() => (bSize = i)}>{l}</button>{/each}
      <span class="weak small">{t("larger shows when an SSD's fast cache runs out")}</span>
    </div>
    <div class="row act">
      {#if bRunning}
        <button onclick={() => testsApi.benchStop()}><Icon name="STOP" /> {t('Stop')}</button>
      {:else}
        <button class="primary" disabled={!bPlan?.ok} onclick={startBench}><Icon name="PLAY" /> {t('Start speed test')}</button>
      {/if}
    </div>
    {#if !bRunning && bPlan}<PlanText text={bPlan.text} />{/if}
  </div>

  {#if bench}
    {@const b = bench}
    <div class="card">
      {#if b.error}<Callout color={RED} icon="X_CIRCLE" title={t('The test failed')} body={b.error} />{/if}
      <p class="row">
        <strong>{b.phase}</strong>
        {#if b.cached}<span style:color={YELLOW}>{t('· this filesystem does not allow bypassing the cache: read results may be too high')}</span>{/if}
      </p>
      {#if !b.finished}<div class="bar"><div style:width="{b.fraction * 100}%"></div></div>{/if}
      <div class="speeds">
        {#each b.rows as r}
          {@const max = Math.max(1, ...b.rows.map((x) => x.speed))}
          <span>{r.name}</span>
          <div class="track"><div style:width="{Math.max(1, (r.speed / max) * 100)}%" style:background={r.write ? YELLOW : 'var(--accent)'}></div></div>
          <strong>{r.speed_text}</strong>
          <span class="weak">{r.extra}</span>
        {/each}
      </div>
      {#if b.curve.length >= 3}
        <h3>{t('Sequential write speed over the test file')}</h3>
        <svg class="curve" viewBox="0 0 1000 110" preserveAspectRatio="none">
          <polyline fill="none" stroke={YELLOW} stroke-width="2" vector-effect="non-scaling-stroke" points={b.curve.map((v, i) => `${(i / (b.curve.length - 1)) * 1000},${110 - v * 110}`).join(' ')} />
        </svg>
        <p class="weak small">{b.curve_top}</p>
        {#if b.drop_note}<p class="weak small">{b.drop_note}</p>{/if}
      {/if}
    </div>
  {/if}
{:else}
  <div class="card">
    <p class="weak">{t('Fills free space with test files, reads everything back and checks every byte. Catches fake-capacity USB sticks and SD cards, bad areas and data that changes after writing. Existing files are not touched; the test files are deleted at the end.')}</p>
    <VolPicker {vols} bind:sel={vVol} bind:custom={vCustom} disabled={vRunning} />
    <div class="row">
      <span class="weak lbl">{t('Amount')}</span>
      <input type="text" class="amount" bind:value={vAmount} disabled={vRunning} placeholder={t('all free space')} />
      <span class="weak small">{t('e.g. 8G; empty = all free space (a small safety margin is kept)')}</span>
    </div>
    <label class="row"><input type="checkbox" bind:checked={vKeep} disabled={vRunning} /> {t('Keep the test files afterwards (to check them again later)')}</label>
    <div class="row act">
      {#if vRunning}
        <button onclick={() => testsApi.verifyStop()}><Icon name="STOP" /> {t('Stop')}</button>
      {:else}
        <button class="primary" disabled={!vPlan?.ok} onclick={startVerify}><Icon name="PLAY" /> {t('Start fill & verify')}</button>
      {/if}
    </div>
    {#if !vRunning && vPlan}<PlanText text={vPlan.text} />{/if}
  </div>

  {#if ver}
    {@const v = ver}
    <div class="card">
      <p class="row"><strong>{v.phase}</strong> <span class="weak">{v.line}</span></p>
      {#if !v.finished}<div class="bar"><div style:width="{v.fraction * 100}%"></div><span>{Math.round(v.fraction * 100)}%</span></div>{/if}
      {#if v.error}<p style:color={YELLOW}>{v.error}</p>{/if}
      <BlockMap cells={v.cells} colors={VER} bind:squares={vSquares} rows={14} />
      <p class="legend">
        <span class="weak">{v.square}</span>
        {#each v.legend as [c, label]}<span><i style:background={VER[c]}></i>{label}</span>{/each}
      </p>
      {#if v.verdict}<p class="verdict" style:color={statusColor(v.level)}>{v.verdict}</p>{/if}
      {#if v.kept}<p class="weak small">{v.kept}</p>{/if}
    </div>
  {/if}
{/if}

<style>
  .intro {
    margin: 0 0 12px;
  }
  .top {
    margin-bottom: 14px;
  }
  .card {
    margin-bottom: 14px;
  }
  .card > p:first-child {
    margin-top: 0;
  }
  .row {
    display: flex;
    gap: 10px;
    align-items: center;
    flex-wrap: wrap;
    margin: 6px 0;
  }
  .act {
    margin-top: 12px;
  }
  .lbl {
    width: 90px;
  }
  .amount {
    width: 120px;
  }
  button.on {
    background: var(--accent-soft);
    color: var(--accent);
    border-color: color-mix(in srgb, var(--accent) 50%, transparent);
  }
  .bar {
    position: relative;
    height: 18px;
    border-radius: 6px;
    background: var(--track);
    overflow: hidden;
    margin: 8px 0;
  }
  .bar div {
    height: 100%;
    background: var(--accent);
    transition: width 0.4s;
  }
  .bar span {
    position: absolute;
    inset: 0;
    text-align: center;
    font-size: 12px;
    line-height: 18px;
  }
  .legend {
    display: flex;
    gap: 14px;
    flex-wrap: wrap;
    font-size: 13px;
    align-items: center;
  }
  .legend i {
    display: inline-block;
    width: 10px;
    height: 10px;
    border-radius: 2px;
    margin-right: 5px;
  }
  .speeds {
    display: grid;
    grid-template-columns: 220px 1fr max-content max-content;
    gap: 8px 14px;
    align-items: center;
    margin: 10px 0;
  }
  .track {
    height: 16px;
    border-radius: 4px;
    background: var(--track);
  }
  .track div {
    height: 100%;
    border-radius: 4px;
  }
  h3 {
    font-size: 15px;
    margin: 14px 0 6px;
  }
  .curve {
    width: 100%;
    height: 110px;
    background: color-mix(in srgb, var(--track) 50%, transparent);
    border-radius: 8px;
  }
  .verdict {
    font-weight: 700;
    white-space: pre-wrap;
  }
</style>
