<script lang="ts">
  import { poller, changed, latest } from '../../lib/poll';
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
  const suggestLatest = latest();
  $effect(() => {
    void src;
    plan = null;
    if (src) suggestLatest(recApi.imgSuggest(src), (s) => (noOther = s == null));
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
    job = changed(job, await recApi.imgStatus(squares));
  }
  onDestroy(poller(poll, () => !!job && !job.finished, 500));
  const running = $derived(!!job && !job.finished);
  const stateColor = $derived(job?.state === 'done' ? GREEN : job?.state === 'running' ? 'var(--text)' : YELLOW);
</script>

<div class="tool-head">
  <h2>{t('Image disk')}</h2>
  <p>{t('Copies a disk to an image file, so you can rescue files from the copy instead of the failing drive. Readable areas are copied first, then bad areas sector by sector. Stop at any time; starting again with the same file resumes. The map file works with GNU ddrescue too.')}</p>
</div>

<section class="card tool-card">
  <div class="form">
    <span class="label-cell">{t('Copy from')}</span>
    <select bind:value={src} disabled={running}>{#each sources as s}<option value={s.path}>{s.label}</option>{/each}</select>
    <span class="label-cell">{t('Save image as')}</span>
    <div class="row nowrap">
      <input type="text" class="grow" bind:value={dest} disabled={running} oninput={() => (plan = null)} placeholder={t('on a different drive, e.g. E:\\rescue\\disk.img')} />
      <button disabled={running} onclick={suggest}>{t('Suggest')}</button>
    </div>
    <span class="label-cell">{t('Retries for bad sectors')}</span>
    <input type="number" min="0" max="5" bind:value={retries} disabled={running} oninput={() => (plan = null)} class="num" />
  </div>
  {#if !running}
    {#if plan}<PlanText text={plan.text} />{/if}
    {#if noOther}<Callout color={YELLOW} icon="USB" title={t('Connect another drive first')} body={t('The image needs a drive to be saved on, and it must not be the disk being copied.')} />{/if}
  {/if}
  {#if error}<Callout color={RED} icon="X_CIRCLE" title={t('Could not start')} body={error} />{/if}
  {#if !running}
    <div class="actions">
      <button onclick={preview}>{t('Preview')}</button>
      <button class="primary" disabled={!plan?.ok} onclick={start}><Icon name="PLAY" /> {t('Start imaging')}</button>
    </div>
  {/if}
</section>

{#if job}
  {@const j = job}
  <section class="card tool-card">
    {#if j.error}
      <Callout color={RED} icon="X_CIRCLE" title={t('Imaging failed')} body={j.error} />
    {:else}
      <div class="row">
        <strong style:color={stateColor}>{j.state_text}</strong>
        <span class="weak small grow">{j.line}</span>
        <strong>{Math.round(j.fraction * 100)}%</strong>
        {#if running}<button onclick={() => recApi.imgStop()}><Icon name="STOP" /> {t('Stop')}</button>{/if}
      </div>
      <div class="progress"><div style:width="{j.fraction * 100}%"></div></div>
      <div class="map"><BlockMap cells={j.cells} colors={COLORS} bind:squares rows={16} /></div>
      <div class="legend"><span class="weak">{j.square}</span>{#each j.legend as [c, l]}<span><i style:background={COLORS[c]}></i>{l}</span>{/each}</div>
      {#if j.finished}
        <div class="actions">
          <span class="weak small">{t('Next:')}</span>
          <button onclick={() => openLost(j.dest)}><Icon name="MAGNIFYING_GLASS" /> {t('Find lost partitions in the image')}</button>
          <button onclick={() => openFiles(j.dest)}><Icon name="ARROW_U_UP_LEFT" /> {t('Recover files from the image')}</button>
        </div>
      {/if}
    {/if}
  </section>
{/if}

<style>
  .num {
    width: 80px;
  }
  .progress {
    height: 6px;
  }
  .map {
    padding: 8px;
    border-radius: var(--radius);
    background: var(--bg);
    border: 1px solid var(--line);
  }
</style>
