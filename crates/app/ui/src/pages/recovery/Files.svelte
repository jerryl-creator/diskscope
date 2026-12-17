<script lang="ts">
  // Recover files: pick a drive, find files (file list or content search),
  // tick them, save them to a different drive. The source is only read.
  import { onDestroy, untrack } from 'svelte';
  import { filesApi, type FilePreview, type FileRow, type FilesQuery, type FilesStatus } from '../../lib/api';
  import { GREEN, RED, YELLOW, human } from '../../lib/format';
  import { t, tf } from '../../lib/i18n';
  import { app } from '../../lib/state.svelte';
  import type { Drive } from '../../lib/api';
  import Icon from '../../components/Icon.svelte';
  import Callout from '../../components/Callout.svelte';

  let { drive, image: handed = '' }: { drive: Drive | undefined; image?: string } = $props();

  let sources = $state<{ label: string; raw: boolean; ssd: boolean }[]>([]);
  let sel = $state(0);
  let imagePath = $state('');
  let freeOnly = $state(true);
  let pickerOpen = $state(false);
  let st = $state<FilesStatus | null>(null);
  let err = $state<string | null>(null);
  let ssdOk = $state(false);

  // The list.
  let q = $state<FilesQuery>({ filter: '', all: false, hide_bad: false, kind: null, sort: 'best', desc: false, offset: 0, limit: 300 });
  let rows = $state<FileRow[]>([]);
  let shown = $state(0);
  let kinds = $state<[number, string, number][]>([]);
  let damaged = $state(0);
  let grid = $state(false);
  let optsOpen = $state(false);

  // Saving.
  let dest = $state('');
  let destProblems = $state<string[]>([]);
  let preview = $state<FilePreview | null>(null);
  let previewUrl = $state<string | null>(null);
  let previewErr = $state<string | null>(null);

  /** Lists the sources; with `pickDrive`, picks the drive's first volume. */
  async function loadSources(refresh: boolean, pickDrive = false) {
    const [v, pick] = await filesApi.sources(refresh, drive?.name ?? null);
    sources = v;
    if (pickDrive && pick != null) sel = pick;
    if (sel >= v.length) sel = 0;
  }

  async function addImage(path = imagePath) {
    err = null;
    try {
      sel = await filesApi.addImage(path);
      await loadSources(false);
      return true;
    } catch (e) {
      err = String(e);
      return false;
    }
  }

  async function start(deep: boolean) {
    err = null;
    try {
      await filesApi.start(sel, deep, freeOnly);
      pickerOpen = false;
    } catch (e) {
      err = String(e);
    }
    poll();
  }

  let lastGen = -1;
  let lastCheck = -1;
  async function poll() {
    st = await filesApi.status();
    const s = st;
    if (s.generation !== lastGen) {
      lastGen = s.generation;
      q.offset = 0;
      q.kind = null;
      reload();
    } else if (s.check && q.hide_bad && Math.floor(s.check.done / 500) !== lastCheck) {
      lastCheck = Math.floor(s.check.done / 500);
      reload();
    } else if (s.check?.running) {
      // Verdicts arrive: refresh the rows shown (cheap) every second or so.
      if (Date.now() - lastReload > 1500) reload();
    }
  }
  let lastReload = 0;
  async function reload() {
    lastReload = Date.now();
    const p = await filesApi.view({ ...q, offset: 0, limit: q.offset + q.limit });
    rows = p.rows;
    shown = p.shown;
    kinds = p.kinds;
    damaged = p.damaged;
  }

  loadSources(false, true).then(async () => {
    const demo = app.info?.demo ?? '';
    if (handed) {
      imagePath = handed;
      if (await addImage(handed)) start(sources[sel]?.raw ?? false);
    } else if ((demo === 'recfiles' || demo === 'recgrid') && app.info?.start_path) {
      imagePath = app.info.start_path;
      if (await addImage(app.info.start_path)) {
        if (demo === 'recgrid') grid = true;
        start(false);
      }
    }
  });
  poll();
  const timer = setInterval(poll, 500);
  onDestroy(() => {
    clearInterval(timer);
    if (previewUrl) URL.revokeObjectURL(previewUrl);
    for (const u of Object.values(thumbs)) if (u) URL.revokeObjectURL(u);
  });

  // Query changes reload the list.
  $effect(() => {
    void [q.filter, q.all, q.hide_bad, q.kind, q.sort, q.desc];
    untrack(() => {
      q.offset = 0;
      if (st?.has_listing) reload();
    });
  });

  // Save to: checked when it or the ticked total changes.
  $effect(() => {
    const d = dest, _b = st?.selected_bytes;
    void _b;
    if (!d.trim()) {
      destProblems = [];
      return;
    }
    const h = setTimeout(async () => (destProblems = await filesApi.destProblems(d, null)), 250);
    return () => clearTimeout(h);
  });

  function sortBy(s: FilesQuery['sort'], descFirst: boolean) {
    if (q.sort === s) q.desc = !q.desc;
    else {
      q.sort = s;
      q.desc = descFirst;
    }
  }

  async function tick(r: FileRow) {
    r.checked = !r.checked;
    await filesApi.tick(r.i, r.checked);
    poll();
  }
  async function selectAll(none: boolean) {
    await filesApi.select(q, none);
    optsOpen = false;
    await reload();
    poll();
  }

  async function open(r: FileRow) {
    previewErr = null;
    if (previewUrl) URL.revokeObjectURL(previewUrl);
    previewUrl = null;
    try {
      preview = await filesApi.preview(r.i);
      if (preview.kind === 'picture') {
        const b = await filesApi.picture(r.i);
        previewUrl = pictureUrl(b, preview.name);
      }
    } catch (e) {
      previewErr = String(e);
    }
  }

  // Thumbnails for the grid, loaded as tiles come into view, a few at a time.
  let thumbs = $state<Record<number, string | null>>({});
  const queue: number[] = [];
  let inFlight = 0;
  function want(i: number) {
    if (i in thumbs || queue.includes(i)) return;
    queue.push(i);
    pump();
  }
  async function pump() {
    while (inFlight < 3 && queue.length) {
      const i = queue.shift()!;
      inFlight++;
      filesApi
        .picture(i)
        .then((b) => (thumbs[i] = pictureUrl(b, rows.find((r) => r.i === i)?.name ?? '')))
        .catch(() => (thumbs[i] = null))
        .finally(() => {
          inFlight--;
          pump();
        });
    }
  }
  function lazy(node: HTMLElement, i: number) {
    const ob = new IntersectionObserver((es) => {
      if (es.some((e) => e.isIntersecting)) {
        want(i);
        ob.disconnect();
      }
    });
    ob.observe(node);
    return { destroy: () => ob.disconnect() };
  }

  async function suggest() {
    const s = await filesApi.suggestDest();
    if (s) dest = s;
    else err = t('Connect another drive first');
  }
  async function recover(only: number | null) {
    err = null;
    try {
      await filesApi.recover(dest, only);
      if (only != null) preview = null;
    } catch (e) {
      err = String(e);
    }
    poll();
  }

  /** A blob URL for picture bytes; RAW files give their embedded JPEG. */
  function pictureUrl(b: ArrayBuffer | number[], name: string): string {
    const ext = name.split('.').pop()?.toLowerCase() ?? '';
    const types: Record<string, string> = { png: 'image/png', gif: 'image/gif', bmp: 'image/bmp', webp: 'image/webp' };
    // Raw responses arrive as an ArrayBuffer or, on some platforms, a number array.
    const bytes = b instanceof ArrayBuffer ? new Uint8Array(b) : Uint8Array.from(b);
    return URL.createObjectURL(new Blob([bytes], { type: types[ext] ?? 'image/jpeg' }));
  }

  function date(unix: number): string {
    if (!unix) return '';
    const d = new Date(unix * 1000);
    const p = (n: number) => String(n).padStart(2, '0');
    return `${d.getFullYear()}-${p(d.getMonth() + 1)}-${p(d.getDate())} ${p(d.getHours())}:${p(d.getMinutes())}`;
  }
  const COND: Record<FileRow['cond'], [string, string]> = {
    good: ['Good', GREEN],
    damaged: ['Damaged', YELLOW],
    empty: ['Empty', 'var(--weak)'],
    overwritten: ['Overwritten', RED],
    incomplete: ['Incomplete', YELLOW],
    unsupported: ['Unsupported', 'var(--weak)'],
    erased: ['Erased', RED],
  };

  const busy = $derived(!!st?.reading || !!st?.copying);
  const folded = $derived(!!st?.current && !pickerOpen);
  const step = $derived(st?.result?.ok && !st.selected ? 4 : st?.copying || st?.selected ? 3 : st?.has_listing || st?.reading ? 2 : 1);
  const selSrc = $derived(sources[sel]);
  const shownSrc = $derived(st?.current ?? selSrc);
</script>

<div class="steps">
  {#each ['Pick the drive', 'Find files', 'Save them'] as name, k}
    {@const n = k + 1}
    <span class="dot" class:done={n < step} class:now={n === step}>{#if n < step}<Icon name="CHECK" size={13} />{:else}{n}{/if}</span>
    <span class:weak={n > step} class:strong={n === step}>{t(name)}</span>
    {#if n < 3}<span class="line" class:done={n < step}></span>{/if}
  {/each}
</div>

{#if folded && st?.current}
  <div class="folded">
    <Icon name={st.current.raw ? 'HARD_DRIVE' : 'HARD_DRIVE'} size={18} color="var(--weak)" />
    <strong class="grow ell">{st.current.label}</strong>
    <button disabled={busy} title={busy ? t('Stop the running task first') : ''} onclick={() => (pickerOpen = true)}>{t('Change')}</button>
  </div>
{:else}
  <div class="card">
    <div class="row">
      <strong>{t('Drive')}</strong>
      <select class="grow" bind:value={sel} disabled={busy}>
        {#if !sources.length}<option value={0}>{t('no NTFS, FAT, exFAT or ext4 volume found')}</option>{/if}
        {#each sources as s, i}<option value={i}>{s.label}</option>{/each}
      </select>
      <button title={t('Look for drives again')} disabled={busy} onclick={() => loadSources(true, true)}><Icon name="ARROW_CLOCKWISE" /></button>
    </div>
    <div class="row">
      <span class="weak">{t('or an image file')}</span>
      <input type="text" class="grow" bind:value={imagePath} placeholder={t('disk or partition image')} disabled={busy} />
      <button disabled={busy || !imagePath.trim()} onclick={() => addImage()}>{t('Add')}</button>
    </div>
    <div class="choices">
      <button class="choice" disabled={busy || !selSrc || selSrc.raw} onclick={() => start(false)}>
        <Icon name="LIGHTNING" size={22} color="var(--accent)" />
        <span><strong>{t('Quick: read the file list')}</strong><span class="weak">{selSrc?.raw ? t('This source has no readable filesystem here: use the deep search.') : t('Recently deleted files, with their names. Seconds.')}</span></span>
      </button>
      <div>
        <button class="choice" disabled={busy || !selSrc} onclick={() => start(true)}>
          <Icon name="MAGNIFYING_GLASS" size={22} color="var(--accent)" />
          <span><strong>{t('Deep: search by content')}</strong><span class="weak">{t('After formatting or a RAW drive. Finds photos, videos and documents; names are lost. Slower.')}</span></span>
        </button>
        {#if selSrc && !selSrc.raw}<label class="row small"><input type="checkbox" bind:checked={freeOnly} /> {t('Free space only (faster; skips files that still exist)')}</label>{/if}
      </div>
    </div>
    <details>
      <summary class="weak small">{t('How does this work?')}</summary>
      <p class="weak small">{t('Quick reads the filesystem\'s own table (NTFS, FAT, exFAT or ext4): every file it still describes, deleted ones included, with names and folders. Deep reads the whole drive looking for the start of photos, videos and documents, so it works after formatting or on a "RAW" drive, but names are lost and it takes as long as reading the drive. Either way the drive is only read; you copy what you pick to another drive.')}</p>
    </details>
    {#if st?.current}<button class="small" onclick={() => (pickerOpen = false)}>{t('Keep current results')}</button>{/if}
  </div>
{/if}

{#if st?.reading}
  <div class="row reading">
    <span class="spin"></span>
    <span>{st.reading.line}</span>
    {#if st.reading.fraction != null}<div class="bar"><div style:width="{st.reading.fraction * 100}%"></div></div>{/if}
    <button onclick={() => filesApi.stop()}>{t('Stop')}</button>
  </div>
{/if}
{#if shownSrc?.ssd && !ssdOk}
  <Callout color={YELLOW} icon="WARNING" title={t('This is an SSD: deleted files may already be erased')} body={t('TRIM wipes them soon after deletion: they read back as zeros (on BitLocker, as random bytes) even when rated Good. Check recovered files before relying on them.')}>
    <button onclick={() => (ssdOk = true)}>{t('Got it')}</button>
  </Callout>
{/if}
{#if st?.error}<Callout color={RED} icon="X_CIRCLE" title={t("Couldn't read this drive")} body={st.error} />{/if}
{#if err}<Callout color={RED} icon="X_CIRCLE" title={t('Could not start')} body={err} />{/if}

{#if st?.has_listing}
  {@const c = st.check}
  {#if c && c.planned > 0 && c.done > 0}
    <div class="hero" style:--c={c.good > 0 ? GREEN : YELLOW}>
      <Icon name={c.good > 0 ? 'SHIELD_CHECK' : 'WARNING'} size={30} color={c.good > 0 ? GREEN : YELLOW} />
      <div>
        <div class="big">{c.good === 1 ? t('1 file looks intact') : tf('{good} files look intact', c.good)}</div>
        <div class="weak">
          {tf('of {} deleted files found', st.deleted)}{#if c.gone > 0}{tf(' · {gone} erased or overwritten', c.gone)}{/if}{#if c.running}{tf(' · still checking ({done} of {})', c.done, c.planned)}{/if}
        </div>
      </div>
    </div>
  {/if}

  <div class="card list">
    <div class="row">
      <strong class="title">{q.all ? tf('{shown_files} files', shown) : tf('{shown_files} deleted files', shown)}</strong>
      <span class="grow"></span>
      <input type="text" class="filter" bind:value={q.filter} placeholder={t('Filter by name or folder')} />
      <div class="menu">
        <button onclick={() => (optsOpen = !optsOpen)}><Icon name="GEAR_SIX" /> {t('Options')}</button>
        {#if optsOpen}
          <div class="pop card">
            <label><input type="checkbox" bind:checked={q.all} /> {t('Include existing files')}</label>
            <label><input type="checkbox" bind:checked={q.hide_bad} /> {t('Hide unrecoverable')}</label>
            <hr />
            <button title={t('Leaves out files the content check found erased or overwritten')} onclick={() => selectAll(false)}>{tf('Select all {what}', q.kind == null ? t('shown') : (kinds.find((k) => k[0] === q.kind)?.[1] ?? '').toLowerCase())}</button>
            <button onclick={() => selectAll(true)}>{t('Select none')}</button>
          </div>
        {/if}
      </div>
      <div class="seg">
        <button class:on={!grid} onclick={() => (grid = false)}><Icon name="ROWS" /> {t('List')}</button>
        <button class:on={grid} title={t('Thumbnails: see which photos are worth recovering')} onclick={() => (grid = true)}><Icon name="GRID_FOUR" /> {t('Grid')}</button>
      </div>
    </div>
    <div class="chips">
      <button class="chip" class:on={q.kind == null} onclick={() => (q.kind = null)}>{tf('All {total}', kinds.reduce((a, k) => a + k[2], 0))}</button>
      {#each kinds as [k, label, n]}
        <button class="chip" class:on={q.kind === k} onclick={() => {
          q.kind = q.kind === k ? null : k;
          if (q.kind === 1) grid = true;
        }}>{label} {n}</button>
      {/each}
      {#if c?.running}<span class="weak small"><span class="spin small-spin"></span> {tf('Checking contents… {done} of {}', c.done, c.planned)}</span>{/if}
      {#if c && c.planned > 0}
        {#if damaged > 0}<span class="pill" style:--c={YELLOW}>{tf('{} damaged', damaged)}</span>{/if}
        {#if c.gone > 0}
          <span class="pill" style:--c={RED}>{tf('{gone} erased or overwritten', c.gone)}</span>
          {#if !q.hide_bad && !c.running}<button class="small" onclick={() => (q.hide_bad = true)}>{t('Hide them')}</button>{/if}
        {/if}
      {/if}
    </div>
    {#if st.note}<Callout color="var(--accent)" icon="INFO" title={t('About this filesystem')} body={st.note} />{/if}

    <div class="heads" class:gridheads={grid}>
      {#if grid}<span class="weak small">{t('Sort by')}</span>{/if}
      <button class="head lead" class:on={q.sort === 'best'} onclick={() => sortBy('best', false)}>{t('Best')}{#if q.sort === 'best'} {q.desc ? '▼' : '▲'}{/if}</button>
      <button class="head size" class:on={q.sort === 'size'} onclick={() => sortBy('size', true)}>{t('Size')}{#if q.sort === 'size'} {q.desc ? '▼' : '▲'}{/if}</button>
      <button class="head date" class:on={q.sort === 'date'} onclick={() => sortBy('date', true)}>{grid ? t('Date') : t('Modified')}{#if q.sort === 'date'} {q.desc ? '▼' : '▲'}{/if}</button>
      <button class="head" class:on={q.sort === 'name'} onclick={() => sortBy('name', false)}>{t('Name')}{#if q.sort === 'name'} {q.desc ? '▼' : '▲'}{/if}</button>
    </div>

    {#if grid}
      <div class="tiles">
        {#each rows as r (r.i)}
          {@const [cl, cc] = COND[r.cond]}
          <div class="tile" class:sel={preview?.i === r.i} class:ticked={r.checked}>
            <button class="thumb" onclick={() => open(r)} title={r.name}>
              {#if r.picture}
                <span class="lazy" use:lazy={r.i}>
                  {#if thumbs[r.i]}<img src={thumbs[r.i]} alt={r.name} />{:else if thumbs[r.i] === null}<Icon name="IMAGE" size={34} color="var(--weak)" />{:else}<span class="spin"></span>{/if}
                </span>
              {:else}
                <Icon name="FILE" size={34} color="var(--weak)" />
              {/if}
              <span class="pill tpill" style:--c={cc}>{t(cl)}</span>
            </button>
            <label class="tname"><input type="checkbox" checked={r.checked} disabled={!r.recoverable} onchange={() => tick(r)} /> <span class="ell">{r.name}</span></label>
            <span class="weak small">{human(r.size)}{r.modified ? ' · ' + date(r.modified).slice(0, 10) : ''}</span>
          </div>
        {/each}
      </div>
    {:else}
      <div class="rows">
        {#each rows as r (r.i)}
          {@const [cl, cc] = COND[r.cond]}
          <div class="frow" class:sel={preview?.i === r.i}>
            <span class="lead">
              <input type="checkbox" checked={r.checked} disabled={!r.recoverable} onchange={() => tick(r)} aria-label={tf('Recover {}', r.name)} />
              <span class="pill" style:--c={cc} title={r.verdict ? `${r.cond_label}\n${r.verdict}` : r.cond_label}>{t(cl)}</span>
            </span>
            <span class="size">{human(r.size)}</span>
            <span class="date weak small">{date(r.modified)}</span>
            <button class="name ell" class:weak={!r.deleted} onclick={() => open(r)} title={`${r.folder ? r.folder + '/' : ''}${r.name}\n${t('Click to preview')}`}>{r.name}</button>
            {#if r.folder}<span class="folder weak small ell"><Icon name="FOLDER_SIMPLE" size={12} /> {r.folder}</span>{/if}
          </div>
        {/each}
      </div>
    {/if}
    {#if rows.length < shown}
      <button class="more" onclick={() => ((q.offset += q.limit), reload())}>{tf('Show {} more', Math.min(q.limit, shown - rows.length))}</button>
    {/if}
    {#if !shown}
      <div class="empty">
        <Icon name="MAGNIFYING_GLASS" size={30} color="var(--weak)" />
        <strong>{st.deleted === 0 && !q.all ? t('No deleted files are recorded here') : t('No files match')}</strong>
        <span class="weak small">{st.deleted === 0 && !q.all ? t('Try the deep search: it finds photos and documents by their content.') : t('Clear the filter or pick another kind.')}</span>
      </div>
    {/if}
    <p class="weak small">{grid ? t('Click a picture to preview it; tick it to recover.') : t('Click a name to preview it before recovering.')}</p>
  </div>

  {#if preview || previewErr}
    <div class="card preview">
      {#if previewErr}
        <Callout color={RED} icon="X_CIRCLE" title={t("Couldn't read this file")} body={previewErr} />
      {:else if preview}
        {@const p = preview}
        <div class="row">
          <strong class="grow ell" title={p.path}>{p.name}</strong>
          <span class="weak">{human(p.size)} · {p.cond_label}</span>
          <button title={t('Close')} onclick={() => (preview = null)}><Icon name="X" /></button>
        </div>
        <p style:color={p.good === true ? GREEN : p.good === false ? RED : 'var(--weak)'}>{p.verdict}</p>
        {#if p.kind === 'picture'}
          {#if previewUrl}<img class="big-img" src={previewUrl} alt={p.name} />{:else}<span class="spin"></span>{/if}
        {:else}
          <pre>{p.text}{p.truncated ? '\n…' : ''}</pre>
        {/if}
        <div class="row">
          <span class="weak small ell grow">{p.path}</span>
          <button class="primary" disabled={!p.recoverable || busy || !dest.trim() || destProblems.length > 0} onclick={() => recover(p.i)}><Icon name="ARROW_U_UP_LEFT" /> {t('Recover this file')}</button>
        </div>
      {/if}
    </div>
  {/if}

  <div class="actionbar card">
    {#if st.result && !st.selected && !st.copying}
      <Callout color={st.result.ok ? GREEN : YELLOW} icon={st.result.ok ? 'CHECK_CIRCLE' : 'WARNING'} title={st.result.title} body={st.result.body}>
        <button onclick={() => filesApi.clearResult()}>{t('Recover more')}</button>
        {#if st.result.dest}<button onclick={() => filesApi.clearResult().then(() => import('../../lib/api').then((m) => m.recApi.revealFile(st!.result!.dest!)))}><Icon name="FOLDER_OPEN" /> {t('Open folder')}</button>{/if}
      </Callout>
    {:else}
      <div class="row">
        <strong class:weak={!st.selected}>{tf('{} selected', st.selected)}</strong>
        <span class="weak">· {human(st.selected_bytes)}</span>
        <span>{t('Save to')}</span>
        <input type="text" class="grow" bind:value={dest} placeholder={t('a folder on a different drive')} disabled={busy} />
        {#if dest.trim() && !destProblems.length}<span class="small" style:color={GREEN}><Icon name="CHECK" /> {t('different drive')}</span>
        {:else if destProblems.length}<span title={destProblems[0]}><Icon name="WARNING" color={YELLOW} /></span>{/if}
        <button disabled={busy} onclick={suggest}>{t('Suggest')}</button>
        {#if st.copying}
          <span class="spin"></span>
          <span>{st.copying.line}</span>
          <button onclick={() => filesApi.stop()}>{t('Stop')}</button>
        {:else}
          <button class="primary" disabled={!st.selected || !dest.trim() || destProblems.length > 0} onclick={() => recover(null)}>
            <Icon name="ARROW_U_UP_LEFT" /> {st.selected === 1 ? t('Recover 1 file') : st.selected ? tf('Recover {} files', st.selected) : t('Recover files')}
          </button>
        {/if}
      </div>
      {#if destProblems.length && dest.trim()}
        <ul class="problems">{#each destProblems as p}<li>{p}</li>{/each}</ul>
      {/if}
      {#if st.result && !st.result.ok && !st.result.dest}<Callout color={RED} icon="X_CIRCLE" title={st.result.title} body={st.result.body} />{/if}
    {/if}
  </div>
{/if}

<style>
  .steps {
    display: flex;
    align-items: center;
    gap: 8px;
    margin-bottom: 12px;
  }
  .dot {
    width: 24px;
    height: 24px;
    border-radius: 50%;
    border: 1px solid var(--border);
    display: inline-flex;
    align-items: center;
    justify-content: center;
    font-size: 13px;
    color: var(--weak);
    flex: none;
  }
  .dot.now {
    border: none;
    background: color-mix(in srgb, var(--accent) 20%, transparent);
    color: var(--accent);
  }
  .dot.done {
    border: none;
    background: color-mix(in srgb, #34c759 20%, transparent);
    color: #34c759;
  }
  .strong {
    font-weight: 700;
  }
  .line {
    flex: 1;
    max-width: 120px;
    height: 1px;
    background: var(--border);
  }
  .line.done {
    background: color-mix(in srgb, #34c759 50%, transparent);
  }
  .card {
    margin-bottom: 12px;
  }
  .folded {
    display: flex;
    align-items: center;
    gap: 10px;
    background: var(--track);
    border-radius: 12px;
    padding: 10px 14px;
    margin-bottom: 12px;
  }
  .row {
    display: flex;
    gap: 10px;
    align-items: center;
    flex-wrap: wrap;
    margin: 6px 0;
  }
  .grow {
    flex: 1;
    min-width: 0;
  }
  .ell {
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }
  .choices {
    display: grid;
    grid-template-columns: 1fr 1fr;
    gap: 12px;
    margin: 12px 0 6px;
  }
  .choice {
    display: flex;
    gap: 12px;
    align-items: flex-start;
    text-align: left;
    width: 100%;
    padding: 14px;
    border-radius: 12px;
    height: auto;
  }
  .choice span {
    display: flex;
    flex-direction: column;
    gap: 3px;
  }
  details {
    margin-top: 6px;
  }
  .reading .bar {
    width: 220px;
    height: 8px;
    border-radius: 4px;
    background: var(--track);
    overflow: hidden;
  }
  .reading .bar div {
    height: 100%;
    background: var(--accent);
  }
  .spin {
    display: inline-block;
    width: 14px;
    height: 14px;
    border: 2px solid var(--track);
    border-top-color: var(--accent);
    border-radius: 50%;
    animation: spin 0.8s linear infinite;
  }
  .small-spin {
    width: 10px;
    height: 10px;
    vertical-align: middle;
  }
  @keyframes spin {
    to {
      transform: rotate(360deg);
    }
  }
  .hero {
    display: flex;
    gap: 16px;
    align-items: center;
    padding: 16px 18px;
    border-radius: 14px;
    margin-bottom: 12px;
    background: color-mix(in srgb, var(--c) 10%, var(--card));
    border: 1px solid color-mix(in srgb, var(--c) 35%, transparent);
  }
  .big {
    font-size: 20px;
    font-weight: 700;
  }
  .title {
    font-size: 16px;
  }
  .filter {
    width: 220px;
  }
  .menu {
    position: relative;
  }
  .pop {
    position: absolute;
    right: 0;
    top: 110%;
    z-index: 5;
    display: flex;
    flex-direction: column;
    gap: 6px;
    min-width: 240px;
    box-shadow: 0 8px 30px rgba(0, 0, 0, 0.35);
  }
  .pop hr {
    border: none;
    border-top: 1px solid var(--border);
    width: 100%;
  }
  .seg {
    display: flex;
  }
  .seg button {
    border-radius: 0;
  }
  .seg button:first-child {
    border-radius: 8px 0 0 8px;
  }
  .seg button:last-child {
    border-radius: 0 8px 8px 0;
  }
  .seg .on,
  .chip.on,
  .head.on {
    color: var(--accent);
    border-color: var(--accent);
  }
  .chips {
    display: flex;
    flex-wrap: wrap;
    gap: 6px;
    align-items: center;
    margin: 8px 0;
  }
  .chip {
    border-radius: 999px;
    padding: 3px 12px;
    font-size: 13px;
  }
  .heads {
    display: flex;
    gap: 0;
    align-items: center;
    border-bottom: 1px solid var(--border);
    padding-bottom: 4px;
    margin-top: 6px;
  }
  .gridheads {
    gap: 8px;
    border: none;
  }
  .head {
    background: none;
    border: none;
    color: var(--weak);
    font-weight: 600;
    font-size: 13px;
    text-align: left;
    padding: 2px 0;
  }
  .heads:not(.gridheads) .lead {
    width: 140px;
  }
  .heads:not(.gridheads) .size {
    width: 90px;
  }
  .heads:not(.gridheads) .date {
    width: 140px;
  }
  .rows {
    max-height: 440px;
    overflow: auto;
  }
  .frow {
    display: flex;
    align-items: center;
    height: 30px;
    font-size: 13.5px;
    border-bottom: 1px solid color-mix(in srgb, var(--border) 40%, transparent);
  }
  .frow.sel {
    background: color-mix(in srgb, var(--accent) 10%, transparent);
  }
  .frow .lead {
    width: 140px;
    display: flex;
    gap: 8px;
    align-items: center;
    flex: none;
  }
  .frow .size {
    width: 90px;
    flex: none;
  }
  .frow .date {
    width: 140px;
    flex: none;
  }
  .frow .name {
    background: none;
    border: none;
    padding: 0;
    text-align: left;
    color: var(--text);
    max-width: 40%;
    cursor: pointer;
  }
  .frow .name.weak {
    color: var(--weak);
  }
  .frow .name:hover {
    text-decoration: underline;
  }
  .folder {
    margin-left: 12px;
    flex: 1;
  }
  .pill {
    display: inline-block;
    padding: 1px 9px;
    border-radius: 999px;
    font-size: 11.5px;
    color: var(--c);
    background: color-mix(in srgb, var(--c) 16%, transparent);
  }
  .tiles {
    display: grid;
    grid-template-columns: repeat(auto-fill, minmax(150px, 1fr));
    gap: 12px;
    max-height: 640px;
    overflow: auto;
    padding-top: 8px;
  }
  .tile {
    display: flex;
    flex-direction: column;
    gap: 3px;
    min-width: 0;
  }
  .thumb {
    position: relative;
    height: 130px;
    width: 100%;
    padding: 0;
    border-radius: 10px;
    overflow: hidden;
    display: flex;
    align-items: center;
    justify-content: center;
    background: var(--track);
  }
  .tile.sel .thumb,
  .tile.ticked .thumb {
    outline: 2px solid var(--accent);
  }
  .lazy {
    width: 100%;
    height: 100%;
    display: flex;
    align-items: center;
    justify-content: center;
  }
  .thumb img {
    width: 100%;
    height: 100%;
    object-fit: cover;
  }
  .tpill {
    position: absolute;
    right: 6px;
    top: 6px;
    background: color-mix(in srgb, var(--c) 30%, rgba(0, 0, 0, 0.6));
  }
  .tname {
    display: flex;
    gap: 6px;
    align-items: center;
    font-size: 13px;
    min-width: 0;
  }
  .more {
    margin-top: 8px;
  }
  .empty {
    display: flex;
    flex-direction: column;
    align-items: center;
    gap: 4px;
    padding: 16px;
  }
  .preview pre {
    max-height: 320px;
    overflow: auto;
    background: var(--track);
    padding: 10px;
    border-radius: 8px;
    font-size: 12px;
  }
  .big-img {
    max-width: 100%;
    max-height: 420px;
    border-radius: 8px;
    display: block;
  }
  .actionbar {
    position: sticky;
    bottom: 0;
    z-index: 4;
    box-shadow: 0 -6px 24px rgba(0, 0, 0, 0.3);
  }
  .problems {
    margin: 4px 0 0;
    color: #e8a317;
    font-size: 13px;
  }
</style>
