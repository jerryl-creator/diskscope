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

  type Goal = 'windows' | 'linux' | 'other';
  let goal = $state<Goal | null>(null);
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

  const step = $derived(!goal ? 0 : !src ? 1 : !dest ? 2 : 3);

  const GOALS: [Goal, string, string, string, string][] = [
    ['windows', 'WINDOWS_LOGO', '#3b9cff', 'Windows', 'Move Windows to a new drive (a bigger or faster SSD), with everything on it.'],
    ['linux', 'LINUX_LOGO', '#f5b83d', 'Linux', 'Move a Linux system to a new drive, with its boot partition and settings.'],
    ['other', 'HARD_DRIVES', 'var(--accent)', 'Something else', 'A data drive, a USB stick or a memory card, or an image file made with Image disk.'],
  ];
  const osName = (o: 'windows' | 'linux') => (o === 'windows' ? 'Windows' : 'Linux');

  /** Drives holding the chosen system first; the rest after. */
  const ranked = $derived.by(() => {
    if (goal !== 'windows' && goal !== 'linux') return { match: [] as DiskOption[], rest: sources };
    const g = goal;
    return { match: sources.filter((d) => d.systems.includes(g)), rest: sources.filter((d) => !d.systems.includes(g)) };
  });

  /** What to know before copying a system, and what to do after. */
  const BEFORE: Record<'windows' | 'linux', string[]> = {
    windows: [
      'Copy it while that Windows is not running: start this computer from a USB stick with DiskSight on it, or connect the drive to another computer.',
      'Shut Windows down fully first (hold Shift while you click Shut down). With Fast Startup it only hibernates, and a hibernated drive is copied half-written.',
      'If the drive uses BitLocker (Device encryption), have its recovery key ready: aka.ms/myrecoverykey.',
    ],
    linux: [
      'Copy it while that Linux is not running: start this computer from a live USB stick with the DiskSight AppImage, or connect the drive to another computer.',
      'Encrypted (LUKS) and LVM setups are copied as they are: the new drive unlocks with the same passphrase.',
    ],
  };
  const AFTER: Record<'windows' | 'linux', string[]> = {
    windows: [
      'To start from the new drive, unplug the old one. If the computer still starts the old way, pick the new drive in the UEFI/BIOS boot menu (often F12, F11 or Esc at power-on).',
    ],
    linux: [
      'The copy keeps the same IDs (UUIDs), so /etc/fstab and the boot loader work on the new drive without changes.',
      'To start from the new drive, unplug the old one. If the computer still starts the old way, pick the new drive in the UEFI/BIOS boot menu (often F12, F11 or Esc at power-on).',
    ],
  };
  const sys = $derived(goal === 'windows' || goal === 'linux' ? goal : null);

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
    if (step === 3) {
      dest = null;
      plan = null;
      typed = '';
    } else if (step === 2) {
      src = null;
      dests = null;
    } else {
      goal = null;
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
    goal = null;
    src = null;
    dest = null;
    plan = null;
    dests = null;
    job = null;
  }
  const typedOk = $derived(!!plan && typed.trim().toLowerCase() === plan.confirm.trim().toLowerCase());

  // Debug screenshots: DISKSIGHT_DEMO=clone with an image path copies it
  // onto the simulated drive (the plan, not the copy).
  // DISKSIGHT_DEMO=clone-windows / clone-linux: stop at the drive list.
  if (app.info?.demo === 'clone-windows') goal = 'windows';
  if (app.info?.demo === 'clone-linux') goal = 'linux';
  if (app.info?.demo === 'clone' && app.info.start_path) {
    goal = 'other';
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
      <span class="row nowrap title"><strong>{d.title}</strong>{#each d.systems as o}<span class="os" class:hit={o === goal}><Icon name={o === 'windows' ? 'WINDOWS_LOGO' : 'LINUX_LOGO'} size={12} /> {osName(o)}</span>{/each}</span>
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
        {#if (j.result === 'done' || j.result === 'bad') && (j.after.length || sys)}<Callout color="var(--accent)" icon="INFO" title={t('What to do now')} body={[...j.after, ...(sys ? AFTER[sys].map((a) => t(a)) : [])].map((a) => '• ' + a).join('\n')} />{/if}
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
      {#each [t('What to copy'), t('Copy from'), t('Copy onto'), t('Check the plan')] as label, k}
        <li class:on={k === step} class:done={k < step}>
          <span class="n">{#if k < step}<Icon name="CHECK" size={12} />{:else}{k + 1}{/if}</span>{label}
        </li>
      {/each}
    </ol>

    <section class="card tool-card">
      {#if step > 0}<button class="ghost back" onclick={back}><Icon name="ARROW_LEFT" size={14} /> {t('Back')}</button>{/if}
      {#if step === 0}
        <div>
          <h3>{t('What do you want to clone?')}</h3>
          <p class="weak small">{t('DiskSight then finds the drive that holds it and tells you what to know before and after.')}</p>
        </div>
        <div class="goals">
          {#each GOALS as [id, icon, color, title, desc]}
            <button class="goal" onclick={() => (goal = id)}>
              <span class="ic" style:--c={color}><Icon name={icon} size={26} {color} /></span>
              <strong>{t(title)}</strong>
              <span class="weak small">{t(desc)}</span>
            </button>
          {/each}
        </div>
      {:else if step === 1}
        <div>
          <h3>{sys ? tf('Which drive holds {}?', osName(sys)) : t('Which drive should be copied?')}</h3>
          <p class="weak small">{t('It is only read. Unreadable spots are retried, then skipped and reported.')}</p>
        </div>
        {#if app.info?.elevated === false}
          <div class="needs-admin">
            <span class="small"><Icon name="LOCK_SIMPLE" size={14} /> {sys ? t('Copying a drive needs administrator rights. As administrator, DiskSight also reads each drive to find Windows and Linux.') : t('Copying a drive needs administrator rights.')}</span>
            <AdminButton />
          </div>
        {/if}
        {#if sys}
          <Callout color="var(--accent)" icon="CHECK_SQUARE" title={t('Before you copy')} body={BEFORE[sys].map((b) => '• ' + t(b)).join('\n')} />
          {#if ranked.match.length}
            <div class="opts">
              {#each ranked.match as d}{@render option(d, 'var(--accent)', () => pickSource({ kind: 'disk', name: d.name }))}{/each}
            </div>
          {:else}
            <p class="small none"><Icon name="INFO" size={14} /> {app.info?.elevated === false ? tf('No connected drive looks like it holds {}. If it is on one of these, pick it anyway; restarting as administrator lets DiskSight look closer.', osName(sys)) : tf('No connected drive looks like it holds {}. If it is on one of these, pick it anyway.', osName(sys))}</p>
          {/if}
          {#if ranked.rest.length}
            <span class="label">{ranked.match.length ? t('Other drives') : t('Connected drives')}</span>
            <div class="opts">
              {#each ranked.rest as d}{@render option(d, 'var(--accent)', () => pickSource({ kind: 'disk', name: d.name }))}{/each}
            </div>
          {/if}
        {:else}
          <div class="opts">
            {#each sources as d}{@render option(d, 'var(--accent)', () => pickSource({ kind: 'disk', name: d.name }))}{/each}
          </div>
        {/if}
        <div class="image">
          <strong class="small"><Icon name="FILE" /> {t('Or an image file')}</strong>
          <p class="weak xsmall">{t('Puts a copy made with Image disk back onto a drive.')}</p>
          <div class="row nowrap">
            <input type="text" class="grow" bind:value={imageText} placeholder={t('path to a .img file')} onkeydown={(e) => e.key === 'Enter' && pickSource({ kind: 'image', path: imageText })} />
            <button disabled={!imageText.trim()} onclick={() => pickSource({ kind: 'image', path: imageText })}>{t('Use')}</button>
          </div>
          {#if imageErr}<p class="small" style:color={RED}>{imageErr}</p>{/if}
        </div>
      {:else if step === 2}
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
          {#if p.after.length || sys}<Callout color="var(--accent)" icon="INFO" title={t('Afterwards')} body={[...p.after, ...(sys ? AFTER[sys].map((a) => t(a)) : [])].map((a) => '• ' + a).join('\n')} />{/if}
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
  .goals {
    display: grid;
    grid-template-columns: repeat(3, minmax(0, 1fr));
    gap: 10px;
  }
  @container (max-width: 640px) {
    .goals {
      grid-template-columns: 1fr;
    }
  }
  .goal {
    background: var(--raised);
    flex-direction: column;
    align-items: flex-start;
    justify-content: flex-start;
    gap: 6px;
    padding: 16px;
    text-align: left;
    white-space: normal;
    border-radius: var(--radius-lg);
  }
  .goal:hover {
    border-color: color-mix(in srgb, var(--accent) 50%, transparent);
    background: var(--raised);
  }
  .goal strong {
    font-size: var(--fs-lg);
    margin-top: 4px;
  }
  .title {
    gap: 8px;
  }
  .os {
    display: inline-flex;
    align-items: center;
    gap: 4px;
    font-size: var(--fs-xs);
    padding: 1px 7px;
    border-radius: 999px;
    color: var(--weak);
    border: 1px solid var(--border);
  }
  .os.hit {
    color: var(--accent);
    border-color: color-mix(in srgb, var(--accent) 45%, transparent);
    background: color-mix(in srgb, var(--accent) 12%, transparent);
  }
  .needs-admin {
    display: flex;
    align-items: center;
    gap: 12px;
    flex-wrap: wrap;
    justify-content: space-between;
    padding: 10px 12px;
    border-radius: var(--radius);
    border: 1px solid color-mix(in srgb, var(--yellow) 35%, transparent);
    background: color-mix(in srgb, var(--yellow) 7%, transparent);
  }
  .needs-admin > span {
    flex: 1 1 260px;
  }
  .none {
    color: var(--weak);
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
