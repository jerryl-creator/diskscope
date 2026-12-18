<script lang="ts">
  import { poller, changed, latest } from '../../lib/poll';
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
    scan = changed(scan, await recApi.lostStatus());
    if (scan?.finished && (!seeded || was === false)) {
      if (!seeded) chosen = [...scan.default_chosen];
      seeded = true;
    }
  }
  const stop = poller(poll, () => !!scan && !scan.finished, 500);
  onDestroy(stop);
  poll().then(() => {
    if (app.info?.demo === 'lost' && app.info.start_path && !scan) {
      useImage = true;
      image = app.info.start_path;
      start();
    }
  });


  const styleLatest = latest();
  $effect(() => {
    const c = [...chosen], g = gpt;
    if (scan?.finished) styleLatest(recApi.lostStyle(c, g), (h) => (hint = h));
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
  /** Shows a found partition in the inspector. */
  function inspectFound(f: NonNullable<typeof scan>['found'][number]) {
    const state = f.state === 'in_table' ? [GREEN, t('in table')] : f.state === 'backup_only' ? [YELLOW, t('backup only')] : [YELLOW, t('missing')];
    app.inspect = {
      icon: 'MAGNIFYING_GLASS',
      title: `${f.fs} · ${f.start}`,
      sub: f.label || undefined,
      color: partColor(f.fs === 'unknown' ? '' : f.fs),
      notes: [state as [string, string]],
      facts: [
        [t('Start'), f.start],
        [t('Size'), f.size],
        [t('Filesystem'), f.fs],
        [t('Label'), f.label || '—'],
        [t('Found by'), f.by],
      ],
    };
  }
  function toggle(i: number) {
    chosen = chosen.includes(i) ? chosen.filter((x) => x !== i) : [...chosen, i].sort((a, b) => a - b);
  }
  const running = $derived(!!scan && !scan.finished);
</script>

<div class="tool-head">
  <h2>{t('Lost partitions')}</h2>
  <p>{t("Finds partitions that vanished from the disk's table, so a missing drive letter can come back. It looks at the backup GPT, filesystem headers at every 1 MiB and old cylinder boundaries, and NTFS backup boot sectors. The scan only reads.")}</p>
</div>

<section class="card tool-card">
  <div class="choices">
    <label class="choice" class:on={!useImage}>
      <input type="radio" bind:group={useImage} value={false} disabled={running} />
      <Icon name="HARD_DRIVE" size={18} />
      <span class="grow"><strong>{t('Disk')}</strong> <span class="weak small">{drive ? `${drive.model || drive.name} (${drive.name})` : '—'}</span></span>
    </label>
    <label class="choice" class:on={useImage}>
      <input type="radio" bind:group={useImage} value={true} disabled={running} />
      <Icon name="FILE" size={18} />
      <strong>{t('Disk image file')}</strong>
      <input type="text" class="grow" bind:value={image} disabled={running || !useImage} placeholder={t('path to a .img made with Image disk')} />
    </label>
  </div>
  <label class="row nowrap small"><input type="checkbox" bind:checked={deep} disabled={running} /> {t('Deep scan: also look inside filesystems that were found (slower; finds partitions hidden by a stale header)')}</label>
  {#if error}<Callout color={RED} icon="X_CIRCLE" title={t("Can't scan this")} body={error} />{/if}
  <div class="actions">
    {#if running}
      <button onclick={() => recApi.lostStop()}><Icon name="STOP" /> {t('Stop')}</button>
    {:else}
      <button class="primary" onclick={start}><Icon name="MAGNIFYING_GLASS" /> {t('Scan')}</button>
    {/if}
  </div>
</section>

{#if scan}
  {@const s = scan}
  {#if s.error}
    <Callout color={RED} icon="X_CIRCLE" title={t('The scan failed')} body={s.error} />
  {:else}
    <section class="card tool-card">
      {#if !s.finished}
        <div class="row"><span class="spin"></span><span class="weak small">{s.line}</span></div>
        <div class="progress"><div style:width="{s.fraction * 100}%"></div></div>
      {:else}
        <strong style:color={s.missing ? YELLOW : undefined}>{s.summary}</strong>
        {#if s.read_only}<Callout color={YELLOW} icon="LOCK_SIMPLE" title={t("The current table can't be changed here")} body={s.read_only} />{/if}
      {/if}
      {#if s.found.length}
        <div class="tablewrap">
          <table class="data">
            <thead><tr><th></th><th>{t('Start')}</th><th>{t('Size')}</th><th>{t('Filesystem')}</th><th>{t('Label')}</th><th>{t('Found by')}</th><th></th></tr></thead>
            <tbody>
              {#each s.found as f, i}
                <tr class="pick" class:picked={app.inspect?.title === `${f.fs} · ${f.start}`} onclick={() => inspectFound(f)}>
                  <!-- svelte-ignore a11y_click_events_have_key_events, a11y_no_noninteractive_element_interactions -->
                  <td onclick={(e) => e.stopPropagation()}><input type="checkbox" checked={chosen.includes(i)} disabled={!s.finished} onchange={() => toggle(i)} aria-label={`${i + 1}`} /></td>
                  <td class="mono">{f.start}</td>
                  <td>{f.size}</td>
                  <td><span class="pill" style:--c={partColor(f.fs === 'unknown' ? '' : f.fs)}>{f.fs}</span></td>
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
        </div>
      {/if}
    </section>

    {#if s.finished && s.found.length && hint}
      <section class="card tool-card">
        <h3>{t('Restore')}</h3>
        <div class="form">
          <span class="label-cell">{t('Partition table:')}</span>
          <div class="row nowrap">
            <select value={hint.gpt ? 'gpt' : 'mbr'} onchange={(e) => (gpt = (e.currentTarget as HTMLSelectElement).value === 'gpt')}>
              <option value="gpt">GPT</option><option value="mbr">MBR</option>
            </select>
            <span class="weak small">{hint.rebuild ? t('a new table is written that lists the chosen partitions') : t('missing partitions are added to the current table')}</span>
          </div>
        </div>
        {#if hint.overlap}<Callout color={RED} icon="WARNING" title={t('The chosen partitions overlap')} body={t('Untick one of each overlapping pair.')} />{/if}
        <p class="weak small">{t('Next you see the change in the partition editor as a dry run. The current table area is backed up before anything is written, and can be restored from there.')}</p>
        <div class="actions">
          <button class="primary" disabled={hint.overlap || !chosen.length} onclick={restore}><Icon name="ARROW_U_UP_LEFT" /> {t('Review restore in partition editor…')}</button>
        </div>
      </section>
    {/if}
  {/if}
{/if}

<style>
  .choices {
    display: flex;
    flex-direction: column;
    gap: 6px;
  }
  .choice {
    display: flex;
    align-items: center;
    gap: 10px;
    padding: 10px 12px;
    border-radius: var(--radius);
    border: 1px solid var(--line);
  }
  .choice.on {
    border-color: color-mix(in srgb, var(--accent) 50%, transparent);
    background: color-mix(in srgb, var(--accent) 6%, transparent);
  }
  .choice input[type='text'] {
    min-width: 260px;
  }
  .progress {
    height: 6px;
  }
  .tablewrap {
    border: 1px solid var(--line);
    border-radius: var(--radius);
    overflow: hidden;
  }
  h3 {
    font-size: var(--fs-lg);
    font-weight: 650;
  }
</style>
