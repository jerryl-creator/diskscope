<script lang="ts">
  // Repair bad sectors, under a finished surface scan that found unreadable
  // sectors or very slow blocks. Plan, a box to tick and the drive's name
  // to type before anything is written; Rust plans again before writing.
  import { onDestroy } from 'svelte';
  import { remapApi, testsApi, type RemapPlan, type RemapView, type SurfaceView } from '../lib/api';
  import { GREEN, RED, YELLOW } from '../lib/format';
  import { t, tf } from '../lib/i18n';
  import { app } from '../lib/state.svelte';
  import Icon from './Icon.svelte';
  import Callout from './Callout.svelte';
  import PlanText from './PlanText.svelte';
  import AdminButton from './AdminButton.svelte';

  let { disk, scan }: { disk: string; scan: SurfaceView } = $props();
  let open = $state(false);
  let refreshSlow = $state(false);
  let plan = $state<RemapPlan | null>(null);
  let understood = $state(false);
  let typed = $state('');
  let err = $state<string | null>(null);
  let job = $state<RemapView | null>(null);

  async function poll() {
    job = await remapApi.status();
  }
  poll();
  const timer = setInterval(poll, 400);
  onDestroy(() => clearInterval(timer));

  async function makePlan() {
    err = null;
    plan = null;
    try {
      plan = await remapApi.plan(disk, refreshSlow);
    } catch (e) {
      err = String(e);
    }
  }
  function openPanel() {
    open = true;
    refreshSlow = scan.bad_count === 0;
    makePlan();
  }
  function close() {
    open = false;
    typed = '';
    understood = false;
  }
  async function start() {
    if (!plan) return;
    err = null;
    try {
      await remapApi.start(disk, plan.token, typed, understood);
      typed = '';
      understood = false;
    } catch (e) {
      err = String(e);
      makePlan();
    }
    poll();
  }
  async function finish(again: boolean) {
    await remapApi.close();
    job = null;
    close();
    if (again) testsApi.surfaceStart(disk).catch((e) => (err = String(e)));
  }
  const typedOk = $derived(!!plan && typed.trim().toLowerCase() === plan.confirm.trim().toLowerCase());
  const show = $derived(scan.finished && !scan.error && scan.disk === disk && (scan.bad_count > 0 || scan.slow_count > 0));

  // Debug screenshots: DISKSIGHT_DEMO=repair opens the panel once the scan ends.
  let demoDone = false;
  $effect(() => {
    if (app.info?.demo === 'repair' && show && !demoDone) {
      demoDone = true;
      openPanel();
    }
  });
</script>

{#if job}
  {@const j = job}
  <div class="card">
    <h3><Icon name="SHIELD_CHECK" /> {t('Repair bad sectors')}</h3>
    {#if !j.finished}
      <div class="row">
        <span class="spin"></span><span>{j.line}</span>
        {#if !j.stopping}<button onclick={() => remapApi.stop()}><Icon name="STOP" /> {t('Stop')}</button>{/if}
      </div>
      <div class="bar"><div style:width="{j.fraction * 100}%"></div></div>
      <p class="weak small">{t('Keep the drive connected. Stopping is safe: sectors already done stay done.')}</p>
      {#if j.summary}<p class="weak">{j.summary}</p>{/if}
    {:else}
      {#if j.result === 'failed'}<Callout color={RED} icon="X_CIRCLE" title={t('The repair failed')} body={j.error ?? ''} />
      {:else if j.result === 'fixed'}<Callout color={GREEN} icon="CHECK_CIRCLE" title={t('Every listed sector reads again')} body={j.summary} />
      {:else if j.result === 'stopped'}<Callout color={YELLOW} icon="WARNING" title={t('Stopped')} body={j.summary} />
      {:else}<Callout color={RED} icon="WARNING" title={t('Some sectors could not be fixed')} body={tf("{}\nThe drive can't replace them (it may be out of spares). Copy your data off it and replace it.", j.summary)} />{/if}
      {#if j.counters.length}
        <p><strong>{t('What the drive reports (SMART), before → after')}</strong></p>
        <table><tbody>{#each j.counters as [n, v]}<tr><td>{n}</td><td class="mono">{v}</td></tr>{/each}</tbody></table>
      {/if}
      {#if j.zeroed}<Callout color={YELLOW} icon="INFO" title={j.zeroed[0]} body={j.zeroed[1]} />{/if}
      {#if j.failed.length}<p class="weak small pre">{j.failed.join('\n')}</p>{/if}
      <div class="row">
        <button title={t('Read the whole drive again to check the repair')} onclick={() => finish(true)}><Icon name="PLAY" /> {t('Scan again')}</button>
        <button onclick={() => finish(false)}>{t('Close')}</button>
      </div>
    {/if}
  </div>
{:else if show}
  {#if !open}
    <Callout color="var(--accent)" icon="SHIELD_CHECK" title={t('Repair bad sectors')} body={scan.bad_count > 0 ? t('A drive swaps an unreadable sector for a spare when the sector is written. DiskSight can write them for you: sectors that still read keep their data; the rest become zeros.') : t('Very slow blocks can be read and written back unchanged, so the drive can move weak sectors before they fail.')}>
      <button onclick={openPanel}>{t('Repair…')}</button>
    </Callout>
  {:else}
    <div class="card">
      <div class="row">
        <h3 class="grow"><Icon name="SHIELD_CHECK" /> {t('Repair bad sectors')}</h3>
        <button onclick={close}>{t('Close')}</button>
      </div>
      {#if scan.slow_count > 0}
        <label class="row"><input type="checkbox" bind:checked={refreshSlow} onchange={makePlan} /> {tf('Also refresh {slow} very slow block(s) (read and written back unchanged)', scan.slow_count)}</label>
      {/if}
      {#if plan}
        {@const p = plan}
        <PlanText text={p.text} />
        <div class="row">
          <button title={t('Read the drive again (after unmounting or closing something)')} onclick={makePlan}><Icon name="ARROW_CLOCKWISE" /> {t('Check again')}</button>
          {#if !p.ok}<AdminButton />{/if}
        </div>
        {#if p.ok}
          <div class="danger">
            <strong style:color={RED}><Icon name="WARNING" /> {tf('This writes to {model}', p.confirm)}</strong>
            {#if p.has_bad}<label class="row"><input type="checkbox" bind:checked={understood} /> {t("I understand that data in sectors that can't be read is replaced with zeros, and that I have a copy of anything important")}</label>{/if}
            <p>{t('Type its name to confirm:')} <code>{p.confirm}</code></p>
            <input type="text" bind:value={typed} placeholder={p.confirm} aria-label={t('Confirmation')} />
            <button class="red" disabled={!typedOk || (p.has_bad && !understood)} title={t("Tick the box and type the drive's name above first")} onclick={start}><Icon name="SHIELD_CHECK" /> {tf('Repair {model}', p.confirm)}</button>
          </div>
        {/if}
      {:else if !err}
        <p class="weak"><span class="spin"></span></p>
      {/if}
      {#if err}<Callout color={RED} icon="X_CIRCLE" title={t('Could not start')} body={err} />{/if}
    </div>
  {/if}
{/if}

<style>
  h3 {
    margin: 0 0 6px;
    font-size: 16px;
  }
  .row {
    display: flex;
    gap: 10px;
    align-items: center;
    margin: 8px 0;
  }
  .grow {
    flex: 1;
  }
  .bar {
    height: 12px;
    border-radius: 6px;
    background: var(--track);
    overflow: hidden;
  }
  .bar div {
    height: 100%;
    background: var(--accent);
  }
  .danger {
    margin-top: 12px;
    padding: 14px;
    border-radius: 14px;
    border: 1px solid color-mix(in srgb, #ef4b4b 40%, transparent);
    background: color-mix(in srgb, #ef4b4b 10%, var(--card));
    display: flex;
    flex-direction: column;
    gap: 8px;
  }
  .danger p {
    margin: 0;
  }
  .red {
    background: #ef4b4b;
    color: white;
    border-color: #ef4b4b;
    font-weight: 700;
    align-self: flex-start;
  }
  .mono {
    font-family: monospace;
    padding-left: 16px;
  }
  .pre {
    white-space: pre-line;
  }
  .spin {
    display: inline-block;
    width: 13px;
    height: 13px;
    border: 2px solid var(--track);
    border-top-color: var(--accent);
    border-radius: 50%;
    animation: spin 0.8s linear infinite;
  }
  @keyframes spin {
    to {
      transform: rotate(360deg);
    }
  }
</style>
