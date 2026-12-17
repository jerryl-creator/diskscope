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

  // Debug screenshots (DISKSIGHT_DEMO=parts|parts-plan): open the image
  // given on the command line; parts-plan also queues edits and reviews.
  const demo = app.info?.demo ?? '';
  const demoImage = (demo === 'parts' || demo === 'parts-plan') && app.info?.start_path ? app.info.start_path : null;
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
    if (demo !== 'parts-plan') return;
    await act(() => partsApi.push({ kind: 'new_table', gpt: true }));
    const free = v?.rows.find((r) => r.kind === 'free');
    if (free) await act(() => partsApi.push({ kind: 'new', free: free.free, size: '24M', type_idx: 0, name: 'data' }));
    review();
  }

  async function act(f: () => Promise<PartsView>) {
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
      dlg = null;
    } catch (e) {
      f.error = String(e);
    }
  }

  const markColor = (m: string) => (m === '+' ? GREEN : m === '~' ? YELLOW : undefined);
  const closeable = $derived(dlg?.d !== 'growing' && !busy);
  const formTitle = (f: Form) =>
    f.kind === 'new' ? t('New partition') : f.kind === 'grow' ? tf('Grow partition #{n}', f.row.number) : f.kind === 'rename' ? tf('Rename partition #{n}', f.row.number) : tf('Type of partition #{n}', f.row.number);
</script>

<p class="weak intro">{t('Changes are queued as a dry run. Nothing is written until you review and confirm.')}</p>

<div class="row">
  <button disabled={v?.pending} onclick={() => open(v?.image ?? null, true)}><Icon name="ARROW_CLOCKWISE" /> {t('Reload')}</button>
  <span class="weak"><Icon name="FLOPPY_DISK" /> {t('Disk image')}</span>
  <input type="text" class="img" bind:value={imageInput} placeholder="/path/to/disk.img" />
  <button disabled={v?.pending} onclick={() => open(imageInput)}><Icon name="FOLDER_SIMPLE" /> {t('Open')}</button>
  {#if v?.image}<button disabled={v.pending} onclick={() => open(null, true)}>{t('Back to disks')}</button>{/if}
</div>

{#if v?.error}
  <Callout color={YELLOW} icon="LOCK_SIMPLE" title={t("This disk's partition table can't be read here")} body={[v.error, ...v.blockers.map((b) => `• ${b}`)].join('\n')} />
  <Callout icon="LIGHTBULB" title={t('Want to practise?')} body={t('Open a disk-image file above: changes to an image never touch a real disk.')} />
{:else if v}
  <div class="card">
    <p class="row"><strong class="big">{v.title}</strong> <span class="weak">{v.info}</span></p>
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
    {#if v.blockers.length}
      <Callout color={RED} icon="LOCK_SIMPLE" title={t('Changes are locked on this disk')} body={v.blockers.join('\n')} />
    {:else}
      <Callout color={GREEN} icon="CHECK_CIRCLE" title={t('Changes allowed')} body={t('Still a dry run: nothing is written until you review and confirm.')} />
    {/if}
  </div>

  <div class="row tools">
    <button onclick={() => (dlg = { d: 'newtable' })}><Icon name="FILE_PLUS" /> {t('New table…')}</button>
    <button disabled={!v.pending} onclick={() => act(partsApi.undo)}><Icon name="ARROW_U_UP_LEFT" /> {t('Undo')}</button>
    <button disabled={!v.pending} onclick={() => act(partsApi.clear)}><Icon name="X_CIRCLE" /> {t('Clear all')}</button>
    <button onclick={() => (dlg = { d: 'restorePath', text: v!.backup_dir, error: null })}><Icon name="CLOCK_COUNTER_CLOCKWISE" /> {t('Restore backup…')}</button>
    <button class="primary" disabled={!v.pending} onclick={review}><Icon name="FLOPPY_DISK" /> {t('Review & write…')}</button>
  </div>

  <div class="card">
    <table>
      <thead><tr><th></th><th>#</th><th>{t('Start')}</th><th>{t('End')}</th><th>{t('Size')}</th><th>{t('Type')}</th><th>{t('Name')}</th><th></th></tr></thead>
      <tbody>
        {#each v.rows as r}
          {#if r.kind === 'part'}
            <tr style:color={markColor(r.mark)}>
              <td>{r.mark}</td>
              <td>{r.number}</td>
              <td>{r.start}</td>
              <td>{r.end}</td>
              <td>{r.size}</td>
              <td><i class="sw" style:background={partColor(r.type_label)}></i>{r.type_label}</td>
              <td>{r.name}{r.bootable ? '  [boot]' : ''}</td>
              <td class="acts">
                <button class="plain" title={t('Grow…')} onclick={() => form('grow', r)}><Icon name="ARROWS_OUT_LINE_HORIZONTAL" /></button>
                <button class="plain" title={t('Change type…')} onclick={() => form('type', r)}><Icon name="TAG" /></button>
                {#if v.style === 'gpt'}<button class="plain" title={t('Rename…')} onclick={() => form('rename', r)}><Icon name="PENCIL_SIMPLE" /></button>{/if}
                {#if v.style === 'mbr'}<button class="plain" title={t('Toggle boot flag')} onclick={() => push({ kind: 'boot', number: r.number, on: !r.bootable })}><Icon name="LIGHTNING" /></button>{/if}
                <button class="plain danger" title={t('Delete')} onclick={() => push({ kind: 'delete', number: r.number })}><Icon name="TRASH" /></button>
              </td>
            </tr>
          {:else}
            <tr class="weak">
              <td></td><td></td><td>{r.start}</td><td>{r.end}</td><td>{r.size}</td><td><em>{t('free space')}</em></td><td></td>
              <td class="acts"><button onclick={() => form('new', r)}><Icon name="PLUS" /> {t('New partition')}</button></td>
            </tr>
          {/if}
        {/each}
      </tbody>
    </table>
    {#if !v.style}<p class="weak">{t('No partition table: use "New table…" to create one.')}</p>{/if}
  </div>

  {#if v.ops.length}
    <Callout color={YELLOW} icon="CLOCK_COUNTER_CLOCKWISE" title={t('Pending changes (dry run, nothing written yet)')} body={v.ops.map((o, i) => `${i + 1}. ${o}`).join('\n')} />
  {:else}
    <p class="weak">{t('No pending changes.')}</p>
  {/if}
  {#if v.message}<p class:err={v.message.startsWith('✗')} class="weak">{v.message}</p>{/if}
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
        <button class="danger-btn" disabled={!plan.ok || busy} onclick={() => write(plan)}>{busy ? t('Writing…') : t('Write now')}</button>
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
        <button class="danger-btn" disabled={!plan.ok || busy} onclick={() => restore(plan)}>{t('Restore now')}</button>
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
  .intro {
    margin: 0 0 12px;
  }
  .row {
    display: flex;
    gap: 10px;
    align-items: center;
    flex-wrap: wrap;
    margin: 0 0 12px;
  }
  .end {
    justify-content: flex-end;
    margin: 14px 0 0;
  }
  .img {
    width: 340px;
  }
  .wide {
    width: 100%;
    box-sizing: border-box;
  }
  .card {
    margin-bottom: 14px;
  }
  .big {
    font-size: 17px;
  }
  .bar {
    display: flex;
    gap: 3px;
    height: 30px;
    margin: 4px 0 12px;
  }
  .seg {
    flex-basis: 0;
    min-width: 6px;
    border-radius: 6px;
    background: var(--c);
    display: flex;
    align-items: center;
    justify-content: center;
    overflow: hidden;
    color: #0b0b0b;
    font-size: 12px;
    font-weight: 500;
  }
  .seg.free {
    background: none;
    border: 1px dashed var(--border);
  }
  .seg.new {
    outline: 2px solid #34c759;
    outline-offset: 1px;
  }
  .seg.changed {
    outline: 2px solid #e8a317;
    outline-offset: 1px;
  }
  .seg span {
    white-space: nowrap;
    overflow: hidden;
    padding: 0 6px;
  }
  table {
    width: 100%;
    border-collapse: collapse;
    font-size: 13px;
  }
  th {
    text-align: left;
    color: var(--weak);
    font-weight: 600;
    padding: 4px 8px;
  }
  td {
    padding: 5px 8px;
    border-top: 1px solid color-mix(in srgb, var(--border) 50%, transparent);
  }
  .acts {
    text-align: right;
    white-space: nowrap;
  }
  .acts .plain {
    padding: 4px 6px;
  }
  .danger {
    color: #ef4b4b;
  }
  .danger-btn {
    color: #ef4b4b;
    border-color: color-mix(in srgb, #ef4b4b 50%, transparent);
  }
  .sw {
    display: inline-block;
    width: 10px;
    height: 10px;
    border-radius: 3px;
    margin-right: 6px;
  }
  .grid {
    display: grid;
    grid-template-columns: 70px 1fr;
    gap: 8px 12px;
    align-items: center;
    margin-top: 10px;
  }
  .err {
    color: #ef4b4b;
    white-space: pre-wrap;
  }
  h2 {
    margin: 0 0 8px;
    font-size: 18px;
  }
  .spin {
    width: 14px;
    height: 14px;
    border: 2px solid var(--border);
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
