<script lang="ts">
  import { onDestroy, untrack } from 'svelte';
  import { recApi, type Drive, type LostView } from '../../lib/api';
  import { GREEN, RED, YELLOW, partColor } from '../../lib/format';
  import { t } from '../../lib/i18n';
  import { app } from '../../lib/state.svelte';
  import Icon from '../../components/Icon.svelte';
  import Callout from '../../components/Callout.svelte';

  let { drive, image: startImage = '', review }: { drive: Drive | undefined; image?: string; review: (disk: string | null) => void } = $props();
  // Only the first value: an image handed over from Image disk.
  let image = $state(untrack(() => startImage));
  let useImage = $state(untrack(() => !!startImage));
  let deep = $state(false);
  let error = $state<string | null>(null);
  let scan = $state<LostView | null>(null);
  let chosen = $state<number[]>([]);
  let seeded = $state(false);
  let gpt = $state<boolean | null>(null);
  let hint = $state<{ gpt: boolean; rebuild: boolean; overlap: boolean } | null>(null);

  async function poll() {
    const was = scan?.finished;
    scan = await recApi.lostStatus();
    if (scan?.finished && (!seeded || was === false)) {
      if (!seeded) chosen = [...scan.default_chosen];
      seeded = true;
    }
  }
  poll().then(() => {
    if (app.info?.demo === 'lost' && app.info.start_path && !scan) {
      useImage = true;
      image = app.info.start_path;
      start();
    }
  });
  const timer = setInterval(poll, 500);
  onDestroy(() => clearInterval(timer));

  $effect(() => {
    const c = [...chosen], g = gpt;
    if (scan?.finished) recApi.lostStyle(c, g).then((h) => (hint = h));
  });

  async function start() {
    error = null;
    try {
      await recApi.lostStart(useImage ? null : drive?.name ?? null, useImage ? image : null, deep);
      seeded = false;
      chosen = [];
      gpt = null;
    } catch (e) {
      error = String(e);
    }
    poll();
  }
  async function restore() {
    if (!hint) return;
    try {
      review(await recApi.lostRestore(chosen, hint.gpt));
    } catch (e) {
      error = String(e);
    }
  }
  function toggle(i: number) {
    chosen = chosen.includes(i) ? chosen.filter((x) => x !== i) : [...chosen, i].sort((a, b) => a - b);
  }
  const running = $derived(!!scan && !scan.finished);
</script>

<div class="card">
  <p class="weak">{t("Finds partitions that vanished from the disk's table, so a missing drive letter can come back. It looks at the backup GPT, filesystem headers at every 1 MiB and old cylinder boundaries, and NTFS backup boot sectors. The scan only reads.")}</p>
  <label class="row"><input type="radio" bind:group={useImage} value={false} disabled={running} /> {t('Disk')} <span class="weak">{drive ? `${drive.model || drive.name} (${drive.name})` : '—'}</span></label>
  <label class="row"><input type="radio" bind:group={useImage} value={true} disabled={running} /> {t('Disk image file')}
    <input type="text" class="grow" bind:value={image} disabled={running || !useImage} placeholder={t('path to a .img made with Image disk')} /></label>
  <label class="row"><input type="checkbox" bind:checked={deep} disabled={running} /> {t('Deep scan: also look inside filesystems that were found (slower; finds partitions hidden by a stale header)')}</label>
  <div class="row">
    {#if running}
      <button onclick={() => recApi.lostStop()}><Icon name="STOP" /> {t('Stop')}</button>
    {:else}
      <button class="primary" onclick={start}><Icon name="PLAY" /> {t('Scan')}</button>
    {/if}
  </div>
  {#if error}<Callout color={RED} icon="X_CIRCLE" title={t("Can't scan this")} body={error} />{/if}
</div>

{#if scan}
  {@const s = scan}
  {#if s.error}
    <Callout color={RED} icon="X_CIRCLE" title={t('The scan failed')} body={s.error} />
  {:else}
    <div class="card">
      {#if !s.finished}
        <p class="weak">{s.line}</p>
        <div class="bar"><div style:width="{s.fraction * 100}%"></div></div>
      {:else}
        <p><strong style:color={s.missing ? YELLOW : undefined}>{s.summary}</strong></p>
        {#if s.read_only}<Callout color={YELLOW} icon="LOCK_SIMPLE" title={t("The current table can't be changed here")} body={s.read_only} />{/if}
      {/if}
      {#if s.found.length}
        <table>
          <thead><tr><th></th><th>{t('Start')}</th><th>{t('Size')}</th><th>{t('Filesystem')}</th><th>{t('Label')}</th><th>{t('Found by')}</th><th></th></tr></thead>
          <tbody>
            {#each s.found as f, i}
              <tr>
                <td><input type="checkbox" checked={chosen.includes(i)} disabled={!s.finished} onchange={() => toggle(i)} aria-label={`${i + 1}`} /></td>
                <td>{f.start}</td>
                <td>{f.size}</td>
                <td style:color={partColor(f.fs === 'unknown' ? '' : f.fs)}>{f.fs}</td>
                <td>{f.label}</td>
                <td class="weak">{f.by}</td>
                <td>
                  {#if f.state === 'in_table'}<span class="pill" style:--c={GREEN}>{t('in table')}</span>
                  {:else if f.state === 'backup_only'}<span class="pill" style:--c={YELLOW}>{t('backup only')}</span>
                  {:else}<span class="pill" style:--c={YELLOW}>{t('missing')}</span>{/if}
                </td>
              </tr>
            {/each}
          </tbody>
        </table>
      {/if}
    </div>

    {#if s.finished && s.found.length && hint}
      <div class="card">
        <h3>{t('Restore')}</h3>
        <div class="row">
          <span>{t('Partition table:')}</span>
          <select value={hint.gpt ? 'gpt' : 'mbr'} onchange={(e) => (gpt = (e.currentTarget as HTMLSelectElement).value === 'gpt')}>
            <option value="gpt">GPT</option><option value="mbr">MBR</option>
          </select>
          <span class="weak">{hint.rebuild ? t('a new table is written that lists the chosen partitions') : t('missing partitions are added to the current table')}</span>
        </div>
        {#if hint.overlap}<Callout color={RED} icon="WARNING" title={t('The chosen partitions overlap')} body={t('Untick one of each overlapping pair.')} />{/if}
        <p class="weak small">{t('Next you see the change in the partition editor as a dry run. The current table area is backed up before anything is written, and can be restored from there.')}</p>
        <button class="primary" disabled={hint.overlap || !chosen.length} onclick={restore}><Icon name="ARROW_U_UP_LEFT" /> {t('Review restore in partition editor…')}</button>
      </div>
    {/if}
  {/if}
{/if}

<style>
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
    margin: 8px 0;
  }
  .grow {
    flex: 1;
    min-width: 260px;
  }
  .bar {
    height: 10px;
    border-radius: 5px;
    background: var(--track);
    overflow: hidden;
  }
  .bar div {
    height: 100%;
    background: var(--accent);
  }
  table {
    width: 100%;
    border-collapse: collapse;
    font-size: 13px;
    margin-top: 8px;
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
  h3 {
    margin: 0 0 8px;
    font-size: 15px;
  }
</style>
