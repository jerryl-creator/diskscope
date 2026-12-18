<script lang="ts">
  import { poller, changed } from '../../lib/poll';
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
    job = changed(job, await cloneApi.status());
  }
  onDestroy(poller(poll, () => !!job && !job.finished));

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
  <button class="opt" disabled={d.locked != null} onclick={pick}>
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
  <div class="tool-head">
    <h2>{t('Clone')}</h2>
  </div>

  {#if job}
    {@const j = job}
    {#if j.finished}
      <section class="card tool-card">
        {#if j.result === 'done'}<Callout color={GREEN} icon="SHIELD_CHECK" title={j.title} body={j.body} />
        {:else if j.result === 'bad'}<Callout color={YELLOW} icon="WARNING" title={j.title} body={j.body} />
        {:else if j.result === 'stopped'}<Callout color={YELLOW} icon="STOP" title={j.title} body={j.body} />
        {:else}<Callout color={RED} icon="X_CIRCLE" title={j.title} body={j.body} />{/if}
        {#if j.reload_note}<Callout color={YELLOW} icon="ARROW_CLOCKWISE" title={t('The new partitions show up after a restart')} body={j.reload_note} />{/if}
        {#if (j.result === 'done' || j.result === 'bad') && j.after.length}<Callout color="var(--accent)" icon="INFO" title={t('What to do now')} body={j.after.map((a) => '• ' + a).join('\n')} />{/if}
        <div class="actions"><button onclick={another}><Icon name="COPY" /> {t('Copy another drive')}</button></div>
      </section>
    {:else}
      <section class="card tool-card">
        <div class="row">
          <span class="spin"></span>
          <strong class="grow">{t('Copying')} · {j.phase}</strong>
          {#if j.stopping}<span class="weak">{t('Stopping…')}</span>{:else}<button onclick={() => cloneApi.stop()}><Icon name="STOP" /> {t('Stop')}</button>{/if}
        </div>
        <div class="sides">
          <span class="pill" style:--c="var(--accent)"><Icon name="HARD_DRIVE" size={12} /> {j.src}</span>
          <Icon name="ARROW_RIGHT" size={14} color="var(--weak)" />
          <span class="pill" style:--c={RED}><Icon name="HARD_DRIVE" size={12} /> {j.dst}</span>
        </div>
        <div class="phase">
          <span class="label">{t('Copy')}</span>
          <div class="progress"><div style:width="{j.copy_fraction * 100}%"></div></div>
          <span class="weak xsmall">{j.copy_line}</span>
        </div>
        <div class="phase">
          <span class="label">{t('Check (read back from the new drive)')}</span>
          <div class="progress"><div style:width="{j.verifying ? j.verify_fraction * 100 : 0}%" style:--c="var(--green)"></div></div>
          <span class="weak xsmall">{j.verify_line}</span>
        </div>
        {#if j.read_errors === 0}
          <Callout color={GREEN} icon="SHIELD_CHECK" title={t('No unreadable spots so far')} body="" />
        {:else}
          <Callout color={YELLOW} icon="WARNING" title={tf('{errs} read error(s) so far', j.read_errors)} body={t('The copy keeps going and comes back to them: first per sector, then once more. What stays unreadable is written as zeros and listed at the end.')} />
        {/if}
        <Callout color="var(--accent)" icon="INFO" title={t('Keep both drives connected')} body={t('Unplugging either one ends the copy. Stopping is safe: the new drive is then left empty (no partition table).')} />
      </section>
    {/if}
  {:else}
    <ol class="stepper">
      {#each [t('Copy from'), t('Copy onto'), t('Check the plan')] as label, k}
        <li class:on={k === step} class:done={k < step}>
          <span class="n">{#if k < step}<Icon name="CHECK" size={12} />{:else}{k + 1}{/if}</span>{label}
        </li>
      {/each}
    </ol>

    <section class="card tool-card">
      {#if step > 0}<button class="ghost back" onclick={back}><Icon name="ARROW_LEFT" size={14} /> {t('Back')}</button>{/if}
      {#if step === 0}
        <div>
          <h3>{t('Which drive should be copied?')}</h3>
          <p class="weak small">{t('It is only read. Unreadable spots are retried, then skipped and reported.')}</p>
        </div>
        <div class="opts">
          {#each sources as d}{@render option(d, 'var(--accent)', () => pickSource({ kind: 'disk', name: d.name }))}{/each}
        </div>
        <div class="image">
          <strong class="small"><Icon name="FILE" /> {t('Or an image file')}</strong>
          <p class="weak xsmall">{t('Puts a copy made with Image disk back onto a drive.')}</p>
          <div class="row nowrap">
            <input type="text" class="grow" bind:value={imageText} placeholder={t('path to a .img file')} onkeydown={(e) => e.key === 'Enter' && pickSource({ kind: 'image', path: imageText })} />
            <button disabled={!imageText.trim()} onclick={() => pickSource({ kind: 'image', path: imageText })}>{t('Use')}</button>
          </div>
          {#if imageErr}<p class="small" style:color={RED}>{imageErr}</p>{/if}
        </div>
      {:else if step === 1}
        <div>
          <h3>{t('Copy it onto which drive?')}</h3>
          <p class="weak small">{t('Everything on that drive is replaced.')} · <Icon name="COPY" size={12} /> {tf('Copying {}', srcLabel)}</p>
        </div>
        <div class="opts">
          {#each dests ?? [] as d}{@render option(d, RED, () => pickDest(d.name))}{/each}
        </div>
        {#if dests && !dests.length}<Callout color={YELLOW} icon="USB" title={t('Connect the new drive')} body={t('No other drive is connected. Plug in the drive to copy onto; it shows up here.')} />{/if}
      {:else}
        <div>
          <h3>{t('Check the plan')}</h3>
          <p class="weak small">{t('Read it once. Nothing is written until you confirm below.')}</p>
        </div>
        {#if planning || !plan}
          <p class="weak"><span class="spin"></span> {t('Reading the partition table and how much space each partition uses…')}</p>
        {:else}
          {@const p = plan}
          <div class="sides">
            <span class="pill" style:--c="var(--accent)"><Icon name="HARD_DRIVE" size={12} /> {p.src}</span>
            <Icon name="ARROW_RIGHT" size={14} color="var(--weak)" />
            <span class="pill" style:--c={RED}><Icon name="HARD_DRIVE" size={12} /> {p.dst}</span>
          </div>
          <PlanText text={p.text} />
          <label class="row nowrap small"><input type="checkbox" bind:checked={grow} onchange={makePlan} /> {t('Grow the last partition to fill the new drive (when it is safe to)')}</label>
          <div class="row">
            <button class="small" title={t('Read both drives again (after plugging, unmounting or closing something)')} onclick={makePlan}><Icon name="ARROW_CLOCKWISE" /> {t('Check again')}</button>
            {#if !p.ok}<AdminButton />{/if}
          </div>
          {#if p.after.length}<Callout color="var(--accent)" icon="INFO" title={t('Afterwards')} body={p.after.map((a) => '• ' + a).join('\n')} />{/if}
          {#if p.ok}
            <div class="danger-zone">
              <h3><Icon name="WARNING" /> {tf('Everything on {model} will be replaced', p.confirm)}</h3>
              <p class="small">{t('Type its name to confirm:')} <code>{p.confirm}</code></p>
              <input type="text" bind:value={typed} placeholder={p.confirm} aria-label={t('Confirmation')} />
              <button class="destructive" disabled={!typedOk} title={typedOk ? '' : t("Type the new drive's name above first")} onclick={start}><Icon name="COPY" /> {tf('Erase {model} and copy', p.confirm)}</button>
            </div>
          {/if}
        {/if}
      {/if}
      {#if err}<Callout color={RED} icon="X_CIRCLE" title={t('Could not start')} body={err} />{/if}
    </section>
  {/if}
</div>

<style>
  .wrap {
    max-width: 820px;
  }
  h3 {
    font-size: var(--fs-lg);
    font-weight: 650;
  }
  .back {
    align-self: flex-start;
    margin: -6px 0 -6px -8px;
  }
  .opts {
    display: flex;
    flex-direction: column;
    gap: 6px;
  }
  .opt {
    background: var(--raised);
    gap: 14px;
    width: 100%;
    text-align: left;
    white-space: normal;
    padding: 12px 14px;
    border-radius: var(--radius);
  }
  .opt:hover:not(:disabled) {
    border-color: color-mix(in srgb, var(--accent) 50%, transparent);
    background: var(--raised);
  }
  .ic {
    width: 42px;
    height: 42px;
    border-radius: 12px;
    flex: none;
    display: grid;
    place-items: center;
    background: color-mix(in srgb, var(--c) 15%, transparent);
  }
  .txt {
    flex: 1;
    display: flex;
    flex-direction: column;
    gap: 2px;
  }
  .image {
    padding: 12px 14px;
    border-radius: var(--radius);
    border: 1px dashed var(--border);
    display: flex;
    flex-direction: column;
    gap: 6px;
  }
  .sides {
    display: flex;
    gap: 8px;
    align-items: center;
    flex-wrap: wrap;
  }
  .phase {
    display: flex;
    flex-direction: column;
    gap: 4px;
  }
  .phase .progress {
    height: 8px;
  }
  .danger-zone input[type='text'] {
    max-width: 360px;
  }
  .destructive {
    align-self: flex-start;
  }
</style>
