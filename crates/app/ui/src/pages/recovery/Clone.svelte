<script lang="ts">
  // Clone: which drive, onto which drive, check the plan and type the new
  // drive's name. Rust plans again before writing and refuses if anything
  // changed since the plan shown here.
  import { onDestroy } from 'svelte';
  import { cloneApi, type CloneJob, type ClonePlan, type CloneSrc, type DiskOption } from '../../lib/api';
  import { GREEN, RED, YELLOW } from '../../lib/format';
  import { t, tf } from '../../lib/i18n';
  import { app } from '../../lib/state.svelte';
  import Icon from '../../components/Icon.svelte';
  import Callout from '../../components/Callout.svelte';
  import PlanText from '../../components/PlanText.svelte';
  import AdminButton from '../../components/AdminButton.svelte';

  let src = $state<CloneSrc | null>(null);
  let dest = $state<string | null>(null);
  let grow = $state(true);
  let sources = $state<DiskOption[]>([]);
  let dests = $state<DiskOption[] | null>(null);
  let srcLabel = $state('');
  let imageText = $state('');
  let imageErr = $state<string | null>(null);
  let plan = $state<ClonePlan | null>(null);
  let planning = $state(false);
  let typed = $state('');
  let err = $state<string | null>(null);
  let job = $state<CloneJob | null>(null);

  cloneApi.sources().then((s) => (sources = s));
  async function poll() {
    job = await cloneApi.status();
  }
  poll();
  const timer = setInterval(poll, 400);
  onDestroy(() => clearInterval(timer));

  const step = $derived(!src ? 0 : !dest ? 1 : 2);

  async function pickSource(s: CloneSrc) {
    imageErr = null;
    try {
      const [label, list] = await cloneApi.dests(s);
      src = s;
      srcLabel = label;
      dests = list;
    } catch (e) {
      if (s.kind === 'image') imageErr = String(e);
      else err = String(e);
    }
  }
  async function makePlan() {
    if (!src || !dest) return;
    planning = true;
    plan = null;
    err = null;
    try {
      plan = await cloneApi.plan(src, dest, grow);
    } catch (e) {
      err = String(e);
    }
    planning = false;
  }
  function pickDest(name: string) {
    dest = name;
    typed = '';
    makePlan();
  }
  function back() {
    err = null;
    if (step === 2) {
      dest = null;
      plan = null;
      typed = '';
    } else {
      src = null;
      dests = null;
    }
  }
  async function start() {
    if (!plan) return;
    err = null;
    try {
      await cloneApi.start(plan.token, typed);
      typed = '';
      plan = null;
    } catch (e) {
      err = String(e);
      // A token works once: show a fresh plan.
      makePlan();
    }
    poll();
  }
  async function another() {
    await cloneApi.reset();
    src = null;
    dest = null;
    plan = null;
    dests = null;
    job = null;
  }
  const typedOk = $derived(!!plan && typed.trim().toLowerCase() === plan.confirm.trim().toLowerCase());

  // Debug screenshots: DISKSIGHT_DEMO=clone with an image path copies it
  // onto the simulated drive (the plan, not the copy).
  if (app.info?.demo === 'clone' && app.info.start_path) {
    const p = app.info.start_path;
    pickSource({ kind: 'image', path: p }).then(() => {
      const fake = dests?.find((d) => d.name === 'test0');
      if (fake) pickDest(fake.name);
    });
  }
</script>

{#snippet option(d: DiskOption, color: string, pick: () => void)}
  <button class="opt card" disabled={d.locked != null} onclick={pick}>
    <span class="ic" style:--c={d.locked != null ? 'var(--weak)' : color}><Icon name={d.icon} size={22} color={d.locked != null ? 'var(--weak)' : color} /></span>
    <span class="txt">
      <strong>{d.title}</strong>
      <span class="weak small">{d.desc}</span>
      {#if d.warn}<span class="small" style:color={YELLOW}><Icon name="WARNING" size={13} /> {d.warn}</span>{/if}
    </span>
    {#if d.locked == null}<Icon name="CARET_RIGHT" color="var(--weak)" />{/if}
  </button>
{/snippet}

<div class="wrap">
  {#if job}
    {@const j = job}
    {#if j.finished}
      {#if j.result === 'done'}<Callout color={GREEN} icon="SHIELD_CHECK" title={j.title} body={j.body} />
      {:else if j.result === 'bad'}<Callout color={YELLOW} icon="WARNING" title={j.title} body={j.body} />
      {:else if j.result === 'stopped'}<Callout color={YELLOW} icon="STOP" title={j.title} body={j.body} />
      {:else}<Callout color={RED} icon="X_CIRCLE" title={j.title} body={j.body} />{/if}
      {#if j.reload_note}<Callout color={YELLOW} icon="ARROW_CLOCKWISE" title={t('The new partitions show up after a restart')} body={j.reload_note} />{/if}
      {#if (j.result === 'done' || j.result === 'bad') && j.after.length}<Callout color="var(--accent)" icon="INFO" title={t('What to do now')} body={j.after.map((a) => '• ' + a).join('\n')} />{/if}
      <button onclick={another}><Icon name="COPY" /> {t('Copy another drive')}</button>
    {:else}
      <h2>{t('Copying')}</h2>
      <p class="weak">{j.src} → {j.dst}</p>
      <p><strong>{j.phase}</strong></p>
      <span class="weak">{t('Copy')}</span>
      <div class="bar"><div style:width="{j.copy_fraction * 100}%"></div></div>
      <p class="weak small">{j.copy_line}</p>
      <span class="weak">{t('Check (read back from the new drive)')}</span>
      <div class="bar"><div class="green" style:width="{j.verifying ? j.verify_fraction * 100 : 0}%"></div></div>
      <p class="weak small">{j.verify_line}</p>
      {#if j.read_errors === 0}
        <Callout color={GREEN} icon="SHIELD_CHECK" title={t('No unreadable spots so far')} body="" />
      {:else}
        <Callout color={YELLOW} icon="WARNING" title={tf('{errs} read error(s) so far', j.read_errors)} body={t('The copy keeps going and comes back to them: first per sector, then once more. What stays unreadable is written as zeros and listed at the end.')} />
      {/if}
      <Callout color="var(--accent)" icon="INFO" title={t('Keep both drives connected')} body={t('Unplugging either one ends the copy. Stopping is safe: the new drive is then left empty (no partition table).')} />
      {#if j.stopping}<span class="weak">{t('Stopping…')}</span>{:else}<button onclick={() => cloneApi.stop()}><Icon name="STOP" /> {t('Stop')}</button>{/if}
    {/if}
  {:else}
    <div class="row">
      {#if step > 0}<button onclick={back}><Icon name="ARROW_LEFT" /> {t('Back')}</button>{/if}
      <span class="grow"></span>
      <span class="weak">{tf('Step {} of 3', step + 1)}</span>
    </div>
    {#if step === 0}
      <h2>{t('Which drive should be copied?')}</h2>
      <p class="weak">{t('It is only read. Unreadable spots are retried, then skipped and reported.')}</p>
      {#each sources as d}{@render option(d, 'var(--accent)', () => pickSource({ kind: 'disk', name: d.name }))}{/each}
      <div class="card">
        <strong><Icon name="FILE" /> {t('Or an image file')}</strong>
        <p class="weak small">{t('Puts a copy made with Image disk back onto a drive.')}</p>
        <div class="row">
          <input type="text" class="grow" bind:value={imageText} placeholder={t('path to a .img file')} onkeydown={(e) => e.key === 'Enter' && pickSource({ kind: 'image', path: imageText })} />
          <button disabled={!imageText.trim()} onclick={() => pickSource({ kind: 'image', path: imageText })}>{t('Use')}</button>
        </div>
        {#if imageErr}<p class="small" style:color={RED}>{imageErr}</p>{/if}
      </div>
    {:else if step === 1}
      <h2>{t('Copy it onto which drive?')}</h2>
      <p class="weak">{t('Everything on that drive is replaced.')}</p>
      <p class="weak"><Icon name="COPY" /> {tf('Copying {}', srcLabel)}</p>
      {#each dests ?? [] as d}{@render option(d, RED, () => pickDest(d.name))}{/each}
      {#if dests && !dests.length}<Callout color={YELLOW} icon="USB" title={t('Connect the new drive')} body={t('No other drive is connected. Plug in the drive to copy onto; it shows up here.')} />{/if}
    {:else}
      <h2>{t('Check the plan')}</h2>
      <p class="weak">{t('Read it once. Nothing is written until you confirm below.')}</p>
      {#if planning || !plan}
        <p class="weak"><span class="spin"></span> {t('Reading the partition table and how much space each partition uses…')}</p>
      {:else}
        {@const p = plan}
        <div class="row pills">
          <span class="pill" style:--c="var(--accent)"><Icon name="HARD_DRIVE" /> {p.src}</span>
          <Icon name="ARROW_RIGHT" color="var(--accent)" />
          <span class="pill" style:--c={RED}><Icon name="HARD_DRIVE" /> {p.dst}</span>
        </div>
        <PlanText text={p.text} />
        <div class="row">
          <button title={t('Read both drives again (after plugging, unmounting or closing something)')} onclick={makePlan}><Icon name="ARROW_CLOCKWISE" /> {t('Check again')}</button>
          {#if !p.ok}<AdminButton />{/if}
        </div>
        <label class="row"><input type="checkbox" bind:checked={grow} onchange={makePlan} /> {t('Grow the last partition to fill the new drive (when it is safe to)')}</label>
        {#if p.after.length}<Callout color="var(--accent)" icon="INFO" title={t('Afterwards')} body={p.after.map((a) => '• ' + a).join('\n')} />{/if}
        {#if p.ok}
          <div class="danger">
            <strong style:color={RED}><Icon name="WARNING" /> {tf('Everything on {model} will be replaced', p.confirm)}</strong>
            <p>{t('Type its name to confirm:')} <code>{p.confirm}</code></p>
            <input type="text" bind:value={typed} placeholder={p.confirm} aria-label={t('Confirmation')} />
            <button class="red" disabled={!typedOk} title={typedOk ? '' : t("Type the new drive's name above first")} onclick={start}><Icon name="COPY" /> {tf('Erase {model} and copy', p.confirm)}</button>
          </div>
        {/if}
      {/if}
    {/if}
    {#if err}<Callout color={RED} icon="X_CIRCLE" title={t('Could not start')} body={err} />{/if}
    <div class="dots">{#each [0, 1, 2] as k}<span class:on={k === step}></span>{/each}</div>
  {/if}
</div>

<style>
  .wrap {
    max-width: 700px;
    margin: 0 auto;
  }
  h2 {
    margin: 8px 0 2px;
    font-size: 20px;
    text-align: center;
  }
  .wrap > p.weak,
  .wrap > p {
    text-align: center;
  }
  .row {
    display: flex;
    gap: 10px;
    align-items: center;
    margin: 8px 0;
  }
  .pills {
    justify-content: center;
  }
  .grow {
    flex: 1;
  }
  .opt {
    display: flex;
    gap: 14px;
    align-items: center;
    width: 100%;
    text-align: left;
    margin-bottom: 8px;
    cursor: pointer;
  }
  .opt:hover:not(:disabled) {
    border-color: var(--accent);
  }
  .ic {
    width: 42px;
    height: 42px;
    border-radius: 12px;
    flex: none;
    display: flex;
    align-items: center;
    justify-content: center;
    background: color-mix(in srgb, var(--c) 15%, transparent);
  }
  .txt {
    flex: 1;
    display: flex;
    flex-direction: column;
    gap: 2px;
  }
  .pill {
    display: inline-flex;
    gap: 6px;
    align-items: center;
    padding: 4px 12px;
    border-radius: 999px;
    color: var(--c);
    background: color-mix(in srgb, var(--c) 15%, transparent);
  }
  .danger {
    margin-top: 14px;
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
  .bar {
    height: 12px;
    border-radius: 6px;
    background: var(--track);
    overflow: hidden;
    margin: 4px 0;
  }
  .bar div {
    height: 100%;
    background: var(--accent);
  }
  .bar .green {
    background: #34c759;
  }
  .dots {
    display: flex;
    gap: 6px;
    justify-content: center;
    margin-top: 16px;
  }
  .dots span {
    width: 8px;
    height: 8px;
    border-radius: 50%;
    background: var(--track);
  }
  .dots .on {
    background: var(--accent);
  }
  .spin {
    display: inline-block;
    width: 13px;
    height: 13px;
    border: 2px solid var(--track);
    border-top-color: var(--accent);
    border-radius: 50%;
    animation: spin 0.8s linear infinite;
    vertical-align: middle;
  }
  @keyframes spin {
    to {
      transform: rotate(360deg);
    }
  }
</style>
