<script lang="ts">
  import { onDestroy } from 'svelte';
  import { recApi, type Drive, type ImgSource, type ImgView, type TokenPlan } from '../../lib/api';
  import { GREEN, RED, YELLOW } from '../../lib/format';
  import { t } from '../../lib/i18n';
  import { app } from '../../lib/state.svelte';
  import Icon from '../../components/Icon.svelte';
  import Callout from '../../components/Callout.svelte';
  import PlanText from '../../components/PlanText.svelte';
  import BlockMap from '../../components/BlockMap.svelte';

  let { drive, openLost, openFiles }: { drive: Drive | undefined; openLost: (img: string) => void; openFiles: (img: string) => void } = $props();
  let sources = $state<ImgSource[]>([]);
  let src = $state('');
  let dest = $state('');
  let retries = $state(1);
  let plan = $state<TokenPlan | null>(null);
  let job = $state<ImgView | null>(null);
  let error = $state<string | null>(null);
  let noOther = $state(false);
  let squares = $state(600);
  const COLORS = ['var(--track)', GREEN, YELLOW, RED];

  recApi.imgSources().then(async (s) => {
    sources = s;
    src = (s.find((x) => x.path && x.disk === drive?.name && x.label.length) ?? s[0])?.path ?? '';
    // Debug screenshots: DISKSIGHT_DEMO=image with a destination path.
    if (app.info?.demo === 'image' && app.info.start_path) {
      const fake = s.find((x) => x.disk === 'test0');
      if (fake) src = fake.path;
      dest = app.info.start_path;
      await preview();
      if (fake && plan?.ok) start();
    }
  });
  $effect(() => {
    void src;
    plan = null;
    if (src) recApi.imgSuggest(src).then((s) => (noOther = s == null));
  });

  async function suggest() {
    const s = await recApi.imgSuggest(src);
    if (s) dest = s;
    plan = null;
  }
  async function preview() {
    error = null;
    try {
      plan = await recApi.imgPlan(src, dest, retries);
    } catch (e) {
      error = String(e);
    }
  }
  async function start() {
    if (!plan) return;
    error = null;
    try {
      await recApi.imgStart(plan.token);
      plan = null;
    } catch (e) {
      error = String(e);
    }
    poll();
  }
  async function poll() {
    job = await recApi.imgStatus(squares);
  }
  poll();
  const timer = setInterval(poll, 500);
  onDestroy(() => clearInterval(timer));
  const running = $derived(!!job && !job.finished);
  const stateColor = $derived(job?.state === 'done' ? GREEN : job?.state === 'running' ? 'var(--text)' : YELLOW);
</script>

<div class="card">
  <p class="weak">{t('Copies a disk to an image file, so you can rescue files from the copy instead of the failing drive. Readable areas are copied first, then bad areas sector by sector. Stop at any time; starting again with the same file resumes. The map file works with GNU ddrescue too.')}</p>
  <div class="form">
    <span>{t('Copy from')}</span>
    <select bind:value={src} disabled={running}>{#each sources as s}<option value={s.path}>{s.label}</option>{/each}</select>
    <span>{t('Save image as')}</span>
    <div class="row">
      <input type="text" class="grow" bind:value={dest} disabled={running} oninput={() => (plan = null)} placeholder={t('on a different drive, e.g. E:\\rescue\\disk.img')} />
      <button disabled={running} onclick={suggest}>{t('Suggest')}</button>
    </div>
    <span>{t('Retries for bad sectors')}</span>
    <input type="number" min="0" max="5" bind:value={retries} disabled={running} oninput={() => (plan = null)} class="num" />
  </div>
  {#if !running}
    <div class="row">
      <button onclick={preview}>{t('Preview')}</button>
      <button class="primary" disabled={!plan?.ok} onclick={start}><Icon name="PLAY" /> {t('Start imaging')}</button>
    </div>
    {#if plan}<PlanText text={plan.text} />{/if}
    {#if noOther}<Callout color={YELLOW} icon="USB" title={t('Connect another drive first')} body={t('The image needs a drive to be saved on, and it must not be the disk being copied.')} />{/if}
  {/if}
  {#if error}<Callout color={RED} icon="X_CIRCLE" title={t('Could not start')} body={error} />{/if}
</div>

{#if job}
  {@const j = job}
  <div class="card">
    {#if j.error}
      <Callout color={RED} icon="X_CIRCLE" title={t('Imaging failed')} body={j.error} />
    {:else}
      <div class="row">
        <strong style:color={stateColor}>{j.state_text}</strong>
        <span class="weak">{j.line}</span>
        <span class="grow"></span>
        {#if running}<button onclick={() => recApi.imgStop()}><Icon name="STOP" /> {t('Stop')}</button>{/if}
      </div>
      <div class="bar"><div style:width="{j.fraction * 100}%"></div><span>{Math.round(j.fraction * 100)}%</span></div>
      <BlockMap cells={j.cells} colors={COLORS} bind:squares rows={16} />
      <p class="legend"><span class="weak">{j.square}</span>{#each j.legend as [c, l]}<span><i style:background={COLORS[c]}></i>{l}</span>{/each}</p>
      {#if j.finished}
        <div class="row">
          <button onclick={() => openLost(j.dest)}><Icon name="MAGNIFYING_GLASS" /> {t('Find lost partitions in the image')}</button>
          <button onclick={() => openFiles(j.dest)}><Icon name="ARROW_U_UP_LEFT" /> {t('Recover files from the image')}</button>
        </div>
      {/if}
    {/if}
  </div>
{/if}

<style>
  .card {
    margin-bottom: 14px;
  }
  .card > p:first-child {
    margin-top: 0;
  }
  .form {
    display: grid;
    grid-template-columns: 180px minmax(0, 560px);
    gap: 10px 12px;
    align-items: center;
    margin: 12px 0;
  }
  .form span {
    color: var(--weak);
  }
  .row {
    display: flex;
    gap: 10px;
    align-items: center;
    flex-wrap: wrap;
    margin: 8px 0;
  }
  .grow {
    flex: 1;
  }
  .num {
    width: 70px;
  }
  .bar {
    position: relative;
    height: 18px;
    border-radius: 6px;
    background: var(--track);
    overflow: hidden;
  }
  .bar div {
    height: 100%;
    background: var(--accent);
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
  }
  .legend i {
    display: inline-block;
    width: 10px;
    height: 10px;
    border-radius: 2px;
    margin-right: 5px;
  }
</style>
