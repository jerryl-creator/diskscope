<script lang="ts">
  import { onDestroy, untrack } from 'svelte';
  import { partsApi, type Drive, type OpSpec, type PartRow, type PartsView, type TokenPlan } from '../lib/api';
  import { app } from '../lib/state.svelte';
  import { GREEN, RED, YELLOW, partColor } from '../lib/format';
  import { t, tf } from '../lib/i18n';
  import Icon from '../components/Icon.svelte';
  import Callout from '../components/Callout.svelte';
  import Dialog from '../components/Dialog.svelte';
  import Lines from '../components/Lines.svelte';

  let { drive }: { drive: Drive } = $props();
  let v = $state<PartsView | null>(null);
  let imageInput = $state('');
  let busy = $state(false);

  type Form = { kind: 'new' | 'grow' | 'rename' | 'type'; row: PartRow; size: string; name: string; typeIdx: number; error: string | null };
  type Dlg =
    | { d: 'form'; f: Form }
    | { d: 'newtable' }
    | { d: 'write'; plan: TokenPlan }
    | { d: 'restorePath'; text: string; error: string | null }
    | { d: 'restore'; plan: TokenPlan }
    | { d: 'info'; title: string; text: string; bad: boolean }
    | { d: 'growing'; note: string; text: string };
  let dlg = $state<Dlg | null>(null);

  const diskName = () => (v?.image ? null : drive.name);

  // Debug screenshots (DISKSIGHT_DEMO=parts|parts-plan|parts-edit): open the
  // image given on the command line; parts-plan also makes a new table,
  // queues a partition and reviews; parts-edit queues one in free space.
  const demo = app.info?.demo ?? '';
  const demoImage = ['parts', 'parts-plan', 'parts-edit'].includes(demo) && app.info?.start_path ? app.info.start_path : null;
  // The image the page shows; null = the picked drive.
  let wantImage: string | null = demoImage;
  if (demoImage) imageInput = demoImage;

  async function open(image: string | null, force = false) {
    wantImage = image;
    v = await partsApi.open(drive.name, image, force);
    wantImage = v.image;
  }
  // Follow the drive list, unless edits are queued (the backend keeps them).
  let first = true;
  $effect(() => {
    void drive.name;
    untrack(() => {
      const p = open(wantImage);
      if (first && demoImage) p.then(demoSteps);
      first = false;
    });
  });

  async function demoSteps() {
    if (demo === 'parts-edit') {
      const free = v?.rows.find((r) => r.kind === 'free');
      if (free) await act(() => partsApi.push({ kind: 'new', free: free.free, size: '200M', type_idx: 0, name: 'Backup' }));
      return;
    }
    if (demo !== 'parts-plan') return;
    await act(() => partsApi.push({ kind: 'new_table', gpt: true }));
    const free = v?.rows.find((r) => r.kind === 'free');
    if (free) await act(() => partsApi.push({ kind: 'new', free: free.free, size: '24M', type_idx: 0, name: 'data' }));
    review();
  }

  async function act(f: () => Promise<PartsView>) {
    // The table changes: drop the selection rather than show old numbers.
    app.inspect = null;
    try {
      v = await f();
    } catch (e) {
      if (v) v.message = `✗ ${e}`;
    }
  }
  const push = (op: OpSpec) => act(() => partsApi.push(op));

  async function review() {
    try {
      dlg = { d: 'write', plan: await partsApi.writePlan() };
    } catch (e) {
      if (v) v.message = `✗ ${e}`;
    }
  }

  let growTimer: ReturnType<typeof setInterval> | undefined;
  onDestroy(() => clearInterval(growTimer));

  async function write(plan: TokenPlan) {
    busy = true;
    try {
      const r = await partsApi.write(diskName(), plan.token);
      v = await partsApi.view();
      if (r.growing) {
        dlg = { d: 'growing', note: '', text: r.text };
        growTimer = setInterval(async () => {
          const g = await partsApi.growStatus(diskName());
          if (!g) return;
          if (g.finished) {
            clearInterval(growTimer);
            v = await partsApi.view();
            dlg = { d: 'info', title: t('Written'), text: g.text, bad: false };
          } else dlg = { d: 'growing', note: g.note, text: g.text };
        }, 400);
      } else dlg = { d: 'info', title: r.ok ? t('Written') : tf('{title}: failed', t('Written')), text: r.text, bad: !r.ok };
    } catch (e) {
      dlg = { d: 'info', title: tf('{title}: failed', t('Written')), text: `✗ ${e}`, bad: true };
      v = await partsApi.view();
    }
    busy = false;
  }

  async function restorePreview(text: string) {
    try {
      dlg = { d: 'restore', plan: await partsApi.restorePlan(diskName(), text) };
    } catch (e) {
      dlg = { d: 'restorePath', text, error: String(e) };
    }
  }

  async function restore(plan: TokenPlan) {
    busy = true;
    try {
      const r = await partsApi.restore(diskName(), plan.token);
      dlg = { d: 'info', title: r.ok ? t('Restored') : tf('{title}: failed', t('Restored')), text: r.text, bad: !r.ok };
    } catch (e) {
      dlg = { d: 'info', title: tf('{title}: failed', t('Restored')), text: `✗ ${e}`, bad: true };
    }
    v = await partsApi.view();
    busy = false;
  }

  function form(kind: Form['kind'], row: PartRow) {
    dlg = { d: 'form', f: { kind, row, size: kind === 'new' || kind === 'grow' ? 'max' : '', name: kind === 'rename' ? row.name : '', typeIdx: 0, error: null } };
  }

  async function submit(f: Form) {
    const op: OpSpec =
      f.kind === 'new'
        ? { kind: 'new', free: f.row.free, size: f.size, type_idx: f.typeIdx, name: f.name }
        : f.kind === 'grow'
          ? { kind: 'grow', number: f.row.number, size: f.size }
          : f.kind === 'rename'
            ? { kind: 'rename', number: f.row.number, name: f.name }
            : { kind: 'set_type', number: f.row.number, type_idx: f.typeIdx };
    try {
      v = await partsApi.push(op);
      app.inspect = null;
      dlg = null;
    } catch (e) {
      f.error = String(e);
    }
  }

  /** Shows a partition or free gap in the inspector, with its (dry-run) actions. */
  function inspect(r: PartRow) {
    if (r.kind === 'free') {
      app.inspect = {
        icon: 'PLUS',
        title: t('free space'),
        sub: r.size,
        color: 'var(--weak)',
        facts: [[t('Start'), String(r.start)], [t('End'), String(r.end)], [t('Size'), r.size]],
        notes: r.free_hint ? [['var(--weak)', r.free_hint]] : [],
        actions: [{ icon: 'PLUS', label: t('New partition'), run: () => form('new', r) }],
      };
      return;
    }
    const pending = r.mark === '+' ? t('New, not written yet') : r.mark === '~' ? t('Changed, not written yet') : null;
    app.inspect = {
      icon: 'SQUARES_FOUR',
      title: `#${r.number} ${r.name || r.type_label}`,
      sub: `${r.type_label} · ${r.size}`,
      color: partColor(r.type_label),
      notes: pending ? [[markColor(r.mark) ?? 'var(--yellow)', pending]] : [],
      facts: [
        [t('Number'), String(r.number)],
        [t('Start'), String(r.start)],
        [t('End'), String(r.end)],
        [t('Size'), r.size],
        [t('Type'), r.type_label],
        ...(r.name ? ([[t('Name'), r.name]] as [string, string][]) : []),
        ...(v?.style === 'mbr' ? ([[t('Bootable'), r.bootable ? t('yes') : t('no')]] as [string, string][]) : []),
      ],
      actions: [
        { icon: 'ARROWS_OUT_LINE_HORIZONTAL', label: t('Grow…'), run: () => form('grow', r) },
        { icon: 'TAG', label: t('Change type…'), run: () => form('type', r) },
        ...(v?.style === 'gpt' ? [{ icon: 'PENCIL_SIMPLE', label: t('Rename…'), run: () => form('rename', r) }] : []),
        ...(v?.style === 'mbr' ? [{ icon: 'LIGHTNING', label: t('Toggle boot flag'), run: () => push({ kind: 'boot', number: r.number, on: !r.bootable }) }] : []),
        { icon: 'TRASH', label: t('Delete'), danger: true, run: () => { app.inspect = null; push({ kind: 'delete', number: r.number }); } },
      ],
    };
  }

  const markColor = (m: string) => (m === '+' ? GREEN : m === '~' ? YELLOW : undefined);
  const closeable = $derived(dlg?.d !== 'growing' && !busy);
  const formTitle = (f: Form) =>
    f.kind === 'new' ? t('New partition') : f.kind === 'grow' ? tf('Grow partition #{n}', f.row.number) : f.kind === 'rename' ? tf('Rename partition #{n}', f.row.number) : tf('Type of partition #{n}', f.row.number);
</script>

<div class="source">
  <span class="weak small"><Icon name="SHIELD_CHECK" size={13} color="var(--green)" /> {t('Changes are queued as a dry run. Nothing is written until you review and confirm.')}</span>
  <span class="grow"></span>
  <div class="imgfield">
    <Icon name="FLOPPY_DISK" size={14} color="var(--weak)" />
    <input type="text" bind:value={imageInput} placeholder={t('Disk image') + ': /path/to/disk.img'} onkeydown={(e) => e.key === 'Enter' && !v?.pending && open(imageInput)} />
    <button class="small" disabled={v?.pending} onclick={() => open(imageInput)}>{t('Open')}</button>
  </div>
  {#if v?.image}<button class="small" disabled={v.pending} onclick={() => open(null, true)}>{t('Back to disks')}</button>{/if}
  <button class="ghost small" title={t('Reload')} disabled={v?.pending} onclick={() => open(v?.image ?? null, true)}><Icon name="ARROW_CLOCKWISE" /></button>
</div>

{#if v?.error}
  <Callout color={YELLOW} icon="LOCK_SIMPLE" title={t("This disk's partition table can't be read here")} body={[v.error, ...v.blockers.map((b) => `• ${b}`)].join('\n')} />
  <Callout icon="LIGHTBULB" title={t('Want to practise?')} body={t('Open a disk-image file above: changes to an image never touch a real disk.')} />
{:else if v}
  <section class="card head">
    <div class="row">
      <h2 class="title">{v.title}</h2>
      <span class="weak small grow">{v.info}</span>
      {#if v.read_only}<span class="pill" style:--c={YELLOW}><Icon name="WARNING" size={11} /> {t('Read-only')}</span>
      {:else if v.blockers.length}<span class="pill" style:--c={RED}><Icon name="LOCK_SIMPLE" size={11} /> {t('Changes are locked on this disk')}</span>
      {:else}<span class="pill" style:--c={GREEN}><Icon name="CHECK_CIRCLE" size={11} /> {t('Changes allowed')}</span>{/if}
    </div>
    <div class="bar">
      {#each v.segs as s}
        <div
          class="seg"
          class:free={!s.type_label}
          class:new={s.mark === '+'}
          class:changed={s.mark === '~'}
          style:flex-grow={Math.max(s.len, v.total * 0.012)}
          style:--c={partColor(s.type_label)}
          title={s.tip}
        >
          <span>{s.label}</span>
        </div>
      {/each}
      {#if !v.segs.length}<div class="seg free" style:flex-grow="1"></div>{/if}
    </div>
    {#if v.read_only}<Callout color={YELLOW} icon="WARNING" title={t('Read-only')} body={v.read_only} />{/if}
    {#if v.blockers.length}<Callout color={RED} icon="LOCK_SIMPLE" title={t('Changes are locked on this disk')} body={v.blockers.join('\n')} />{/if}
  </section>

  <div class="editor">
    <section class="card flush main">
      <div class="toolbar">
        <button class="small" onclick={() => (dlg = { d: 'newtable' })}><Icon name="FILE_PLUS" /> {t('New table…')}</button>
        <button class="small" disabled={!v.pending} onclick={() => act(partsApi.undo)}><Icon name="ARROW_U_UP_LEFT" /> {t('Undo')}</button>
        <button class="small" disabled={!v.pending} onclick={() => act(partsApi.clear)}><Icon name="X_CIRCLE" /> {t('Clear all')}</button>
        <span class="grow"></span>
        <button class="small" onclick={() => (dlg = { d: 'restorePath', text: v!.backup_dir, error: null })}><Icon name="CLOCK_COUNTER_CLOCKWISE" /> {t('Restore backup…')}</button>
      </div>
      {#if v.rows.length}<table class="data">
        <thead><tr><th></th><th class="num">#</th><th class="num">{t('Start')}</th><th class="num">{t('End')}</th><th class="num">{t('Size')}</th><th>{t('Type')}</th><th>{t('Name')}</th><th></th></tr></thead>
        <tbody>
          {#each v.rows as r}
            {#if r.kind === 'part'}
              <tr class="pick" class:picked={app.inspect?.title.startsWith(`#${r.number} `)} style:color={markColor(r.mark)} class:marked={!!r.mark.trim()} onclick={() => inspect(r)}>
                <td class="mark">{r.mark}</td>
                <td class="num">{r.number}</td>
                <td class="num mono">{r.start}</td>
                <td class="num mono">{r.end}</td>
                <td class="num">{r.size}</td>
                <td><span class="row nowrap"><i class="sw" style:background={partColor(r.type_label)}></i>{r.type_label}</span></td>
                <td>{r.name}{#if r.bootable}&nbsp;<span class="pill">boot</span>{/if}</td>
                <!-- svelte-ignore a11y_click_events_have_key_events, a11y_no_noninteractive_element_interactions -->
                <td class="acts" onclick={(e) => e.stopPropagation()}>
                  <button class="plain" title={t('Grow…')} onclick={() => form('grow', r)}><Icon name="ARROWS_OUT_LINE_HORIZONTAL" /></button>
                  <button class="plain" title={t('Change type…')} onclick={() => form('type', r)}><Icon name="TAG" /></button>
                  {#if v.style === 'gpt'}<button class="plain" title={t('Rename…')} onclick={() => form('rename', r)}><Icon name="PENCIL_SIMPLE" /></button>{/if}
                  {#if v.style === 'mbr'}<button class="plain" title={t('Toggle boot flag')} onclick={() => push({ kind: 'boot', number: r.number, on: !r.bootable })}><Icon name="LIGHTNING" /></button>{/if}
                  <button class="plain danger" title={t('Delete')} onclick={() => push({ kind: 'delete', number: r.number })}><Icon name="TRASH" /></button>
                </td>
              </tr>
            {:else}
              <tr class="freerow pick" onclick={() => inspect(r)}>
                <td></td><td></td><td class="num mono weak">{r.start}</td><td class="num mono weak">{r.end}</td><td class="num weak">{r.size}</td><td colspan="2" class="weak"><em>{t('free space')}</em></td>
                <td class="acts"><button class="small" onclick={(e) => (e.stopPropagation(), form('new', r))}><Icon name="PLUS" /> {t('New partition')}</button></td>
              </tr>
            {/if}
          {/each}
        </tbody>
      </table>{/if}
      {#if !v.style}<p class="weak small pad">{t('No partition table: use "New table…" to create one.')}</p>{/if}
    </section>

    <aside class="card pending">
      <span class="label">{t('Pending changes (dry run, nothing written yet)')}</span>
      {#if v.ops.length}
        <ol>
          {#each v.ops as o}<li>{o}</li>{/each}
        </ol>
      {:else}
        <p class="weak small">{t('No pending changes.')}</p>
      {/if}
      {#if v.message}<p class="small" class:err={v.message.startsWith('✗')} class:weak={!v.message.startsWith('✗')}>{v.message}</p>{/if}
      <button class="primary" disabled={!v.pending} onclick={review}><Icon name="FLOPPY_DISK" /> {t('Review & write…')}</button>
    </aside>
  </div>
{/if}

{#if dlg}
  <Dialog width={dlg.d === 'write' || dlg.d === 'restore' ? 640 : 500} onclose={() => closeable && (dlg = null)}>
    {#if dlg.d === 'form'}
      {@const f = dlg.f}
      <h2>{formTitle(f)}</h2>
      {#if f.kind === 'new'}<p class="weak">{f.row.free_hint}</p>{/if}
      {#if f.kind === 'grow'}<p class="weak">{f.row.grow_hint}</p>{/if}
      <div class="grid">
        {#if f.kind === 'new' || f.kind === 'grow'}<span>{t('Size')}</span><input type="text" bind:value={f.size} placeholder={t('max, 20G, 512M')} />{/if}
        {#if f.kind === 'new' || f.kind === 'type'}
          <span>{t('Type')}</span>
          <select bind:value={f.typeIdx}>{#each v?.kinds ?? [] as k, i}<option value={i}>{k}</option>{/each}</select>
        {/if}
        {#if f.kind === 'rename' || (f.kind === 'new' && v?.style === 'gpt')}<span>{t('Name')}</span><input type="text" bind:value={f.name} />{/if}
      </div>
      {#if f.error}<p class="err">{f.error}</p>{/if}
      <div class="row end">
        <button class="primary" onclick={() => submit(f)}>{t('Queue change (dry run)')}</button>
        <button onclick={() => (dlg = null)}>{t('Cancel')}</button>
      </div>
    {:else if dlg.d === 'newtable'}
      <h2>{t('New partition table')}</h2>
      <p>{t('Replaces the table with a new, empty one. Data stays on the disk, but no partition will be listed any more.')}</p>
      <p class="weak">{t('This is only queued; nothing is written until you review and confirm.')}</p>
      <div class="row end">
        <button onclick={() => ((dlg = null), push({ kind: 'new_table', gpt: true }))}>{t('GPT (recommended)')}</button>
        <button onclick={() => ((dlg = null), push({ kind: 'new_table', gpt: false }))}>{t('MBR (old BIOS, ≤ 2 TiB)')}</button>
        <button onclick={() => (dlg = null)}>{t('Cancel')}</button>
      </div>
    {:else if dlg.d === 'write'}
      {@const plan = dlg.plan}
      <h2>{t('Write partition table?')}</h2>
      <Lines text={plan.text} />
      <div class="row end">
        <button class="destructive" disabled={!plan.ok || busy} onclick={() => write(plan)}>{busy ? t('Writing…') : t('Write now')}</button>
        <button disabled={busy} onclick={() => (dlg = null)}>{t('Cancel')}</button>
      </div>
    {:else if dlg.d === 'restorePath'}
      {@const r = dlg}
      <h2>{t('Restore backup')}</h2>
      <p>{t('Backup file (.ptbak) to restore onto the current disk or image:')}</p>
      <input type="text" class="wide" bind:value={r.text} />
      {#if r.error}<p class="err">{r.error}</p>{/if}
      <div class="row end">
        <button class="primary" onclick={() => restorePreview(r.text)}>{t('Preview (dry run)')}</button>
        <button onclick={() => (dlg = null)}>{t('Cancel')}</button>
      </div>
    {:else if dlg.d === 'restore'}
      {@const plan = dlg.plan}
      <h2>{t('Restore partition table?')}</h2>
      <Lines text={plan.text} />
      <div class="row end">
        <button class="destructive" disabled={!plan.ok || busy} onclick={() => restore(plan)}>{t('Restore now')}</button>
        <button disabled={busy} onclick={() => (dlg = null)}>{t('Cancel')}</button>
      </div>
    {:else if dlg.d === 'growing'}
      <h2>{t('Growing the filesystem')}</h2>
      <Lines text={dlg.text} />
      <p class="row"><span class="spin"></span> {dlg.note}</p>
      <p class="weak">{t('Do not unplug the disk or turn off the computer.')}</p>
    {:else}
      <h2>{dlg.title}</h2>
      <Lines text={dlg.text} bad={dlg.bad} />
      <div class="row end"><button class="primary" onclick={() => (dlg = null)}>OK</button></div>
    {/if}
  </Dialog>
{/if}

<style>
  .source {
    display: flex;
    align-items: center;
    gap: 8px;
    flex-wrap: wrap;
    margin-bottom: 12px;
  }
  .imgfield {
    display: flex;
    align-items: center;
    gap: 6px;
    padding: 2px 3px 2px 10px;
    border: 1px solid var(--line);
    border-radius: 9px;
    background: var(--bg);
  }
  .imgfield input {
    border: none;
    background: none;
    outline: none;
    width: 300px;
    min-height: 26px;
    padding: 0;
  }
  .head {
    display: flex;
    flex-direction: column;
    gap: 12px;
    margin-bottom: 14px;
  }
  .title {
    font-size: var(--fs-lg);
    font-weight: 650;
  }
  .bar {
    display: flex;
    gap: 3px;
    height: 38px;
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
  .seg.free {
    background: none;
    border: 1px dashed var(--border);
  }
  .seg.new {
    outline: 2px solid var(--green);
    outline-offset: 1px;
  }
  .seg.changed {
    outline: 2px solid var(--yellow);
    outline-offset: 1px;
  }
  .seg span {
    white-space: nowrap;
    overflow: hidden;
    padding: 0 6px;
  }
  .editor {
    display: grid;
    grid-template-columns: minmax(0, 1fr) 300px;
    gap: 14px;
    align-items: start;
  }
  @container (max-width: 820px) {
    .editor {
      grid-template-columns: 1fr;
    }
  }
  .toolbar {
    display: flex;
    gap: 6px;
    align-items: center;
    padding: 10px 12px;
    border-bottom: 1px solid var(--line);
    background: var(--raised);
  }
  .mark {
    width: 18px;
    font-weight: 700;
  }
  tr.marked td {
    background: color-mix(in srgb, currentColor 6%, transparent);
  }
  .freerow td {
    background: repeating-linear-gradient(135deg, transparent 0 6px, color-mix(in srgb, var(--border) 25%, transparent) 6px 7px);
  }
  .acts {
    text-align: right;
    white-space: nowrap;
  }
  .acts .plain {
    padding: 4px 6px;
  }
  .danger {
    color: var(--red);
  }
  .sw {
    display: inline-block;
    width: 10px;
    height: 10px;
    border-radius: 3px;
    flex: none;
  }
  .pad {
    padding: 12px;
  }
  .pending {
    position: sticky;
    top: 0;
    display: flex;
    flex-direction: column;
    gap: 10px;
    padding: 16px;
  }
  .pending ol {
    margin: 0;
    padding-left: 20px;
    display: flex;
    flex-direction: column;
    gap: 4px;
    font-size: var(--fs-sm);
    color: var(--yellow);
  }
  .pending .primary {
    justify-content: center;
  }
  .row.end {
    justify-content: flex-end;
    margin-top: 14px;
  }
  .grid {
    display: grid;
    grid-template-columns: 70px 1fr;
    gap: 8px 12px;
    align-items: center;
    margin-top: 10px;
  }
  .wide {
    width: 100%;
  }
  .err {
    color: var(--red);
    white-space: pre-wrap;
  }
  h2 {
    margin: 0 0 8px;
    font-size: var(--fs-lg);
    font-weight: 650;
  }
</style>
