<script lang="ts">
  import type { Drive } from '../lib/api';
  import { spaceApi } from '../lib/api';
  import { space, type View } from '../lib/space.svelte';
  import { human, thousands } from '../lib/format';
  import { t, tf } from '../lib/i18n';
  import Icon from '../components/Icon.svelte';
  import Treemap from '../components/Treemap.svelte';
  import FolderList from '../components/FolderList.svelte';
  import FilesFinder from '../components/FilesFinder.svelte';
  import Details from '../components/Details.svelte';
  import TrashDialog from '../components/TrashDialog.svelte';
  import CleanupDialog from '../components/CleanupDialog.svelte';

  /** The drive whose main volume to show; none on the Folders page. */
  let { drive = null }: { drive?: Drive | null } = $props();

  const mount = $derived.by(() => {
    if (!drive) return null;
    const ps = drive.partitions.filter((p) => p.fs_total != null && p.mount && p.mount !== '[swap]');
    ps.sort((a, b) => b.size - a.size);
    return ps[0]?.mount ?? null;
  });

  $effect(() => {
    if (drive && mount && space.scannedFor !== drive.name) space.scan(mount, drive.name);
    else if (!drive && space.scannedFor) {
      // Leaving a drive's Space for Folders: keep the result, but it's a folder scan now.
      space.scannedFor = null;
    }
    space.poll();
  });

  $effect(() => {
    if (!drive && !space.input) spaceApi.home().then((h) => (space.input ||= h));
  });

  const views: [View, string, string][] = [
    ['treemap', 'SQUARES_FOUR', 'Treemap'],
    ['list', 'ROWS', 'List'],
    ['files', 'MAGNIFYING_GLASS', 'Files'],
  ];
  const st = $derived(space.status);
  const f = $derived(space.folder);
  const cleanable = $derived(space.suggestions.reduce((a, s) => a + s.size, 0));
  const kinds = $derived([...new Set(space.suggestions.map((s) => s.kind.toLowerCase()))].slice(0, 3).join(', '));
</script>

{#if drive && !mount}
  <div class="empty">
    <Icon name="FOLDER_SIMPLE" size={40} />
    <strong>{t('Nothing on this drive is mounted, so there are no folders to look into.')}</strong>
  </div>
{:else}
  <div class="space">
    {#if !drive}
      <div class="section-head">
        <div class="grow">
          <h1>{t('Folders')}</h1>
          <p>{t('What is using the space, largest first.')}</p>
        </div>
      </div>
    {/if}

    <form class="toolbar" onsubmit={(e) => { e.preventDefault(); space.scan(space.input, drive?.name ?? null); }}>
      <button type="button" class="ghost" title={t('Up')} disabled={!space.path.length} onclick={() => space.up()}><Icon name="ARROW_UP" /></button>
      <div class="path">
        <Icon name="FOLDER_SIMPLE" size={15} color="var(--weak)" />
        <input bind:value={space.input} spellcheck="false" aria-label={t('Folder')} />
      </div>
      {#if st?.running}
        <button type="button" onclick={() => spaceApi.cancel()}><Icon name="STOP" /> {t('Cancel')}</button>
      {:else}
        <button type="submit" class="primary"><Icon name="MAGNIFYING_GLASS" /> {t('Scan')}</button>
      {/if}
      {#if f && !st?.running}
        <div class="views" role="tablist">
          {#each views as [v, icon, label]}
            <button type="button" role="tab" aria-selected={space.view === v} class:on={space.view === v} title={t(label)} onclick={() => (space.view = v)}><Icon name={icon} /> <span>{t(label)}</span></button>
          {/each}
        </div>
      {/if}
    </form>

    {#if space.error || st?.error}<div class="error">{space.error ?? st?.error}</div>{/if}

    {#if st?.running}
      <div class="card running">
        <span class="spin big"></span>
        <div>
          <strong>{t('Scanning…')}</strong>
          <div class="weak">{tf('{} files · {}', thousands(st.files), human(st.bytes))}</div>
        </div>
      </div>
    {:else if f}
      {#if space.suggestions.length}
        <div class="clean">
          <span class="ico"><Icon name="BROOM" size={18} color="var(--accent)" /></span>
          <div class="grow">
            <strong>{tf('{} can be cleaned up', human(cleanable))}</strong>
            <span class="weak small">{tf('· {} items: {}', space.suggestions.length, kinds)}</span>
          </div>
          <button class="primary" onclick={() => (space.cleanupOpen = true)}>{t('Review')}</button>
        </div>
      {/if}

      <nav class="crumbs">
        {#each f.crumbs as c, i}
          {#if i}<Icon name="CARET_RIGHT" size={11} color="var(--weak)" />{/if}
          <button class="plain" class:here={i === f.crumbs.length - 1} onclick={() => space.up(f.crumbs.length - 1 - i)}>{c}</button>
        {/each}
        {#if f.partial}<span class="pill" style:--c="var(--yellow)">{t('some folders unreadable')}</span>{/if}
        <span class="grow"></span>
        <span class="weak small">{human(f.size)}</span>
      </nav>

      <div class="body">
        <div class="main card flush">
          {#if space.view === 'treemap'}
            <div class="map"><Treemap tiles={f.children} /></div>
          {:else if space.view === 'list'}
            <div class="scroll fill"><FolderList folder={f} /></div>
          {:else}
            <div class="scroll fill pad"><FilesFinder /></div>
          {/if}
        </div>
        <Details folder={f} />
      </div>

      <div class="legend">
        {#each f.cats.map((b, i) => [b, i]).filter(([b]) => b > 0).sort((a, b) => b[0] - a[0]) as [b, i]}
          <span><i style:background="var(--cat-{i})"></i>{f.cat_names[i]} <span class="weak">{human(b)} · {Math.round((b / Math.max(f.size, 1)) * 100)}%</span></span>
        {/each}
      </div>
    {:else if !st?.has_tree}
      <div class="empty card">
        <Icon name="CHART_PIE_SLICE" size={40} />
        <strong>{t('Pick a folder and press Scan to see what fills it.')}</strong>
      </div>
    {/if}
  </div>
{/if}

{#if space.confirm}<TrashDialog />{/if}
{#if space.cleanupOpen}<CleanupDialog />{/if}

<style>
  .space {
    display: flex;
    flex-direction: column;
    gap: 12px;
    flex: 1;
    min-height: 0;
  }
  h1 {
    font-size: var(--fs-2xl);
    font-weight: 650;
  }
  .toolbar {
    display: flex;
    gap: 8px;
    align-items: center;
  }
  .path {
    flex: 1;
    display: flex;
    align-items: center;
    gap: 8px;
    padding-left: 10px;
    background: var(--bg);
    border: 1px solid var(--line);
    border-radius: 9px;
  }
  .path:focus-within {
    border-color: color-mix(in srgb, var(--accent) 60%, transparent);
  }
  .path input {
    flex: 1;
    border: none;
    background: none;
    outline: none;
    padding-left: 0;
  }
  .views {
    display: flex;
    padding: 3px;
    gap: 2px;
    border-radius: 10px;
    background: var(--raised);
    border: 1px solid var(--line);
    margin-left: 6px;
  }
  .views button {
    min-height: 26px;
    padding: 2px 10px;
    border: none;
    border-radius: 7px;
    background: none;
    color: var(--weak);
    font-size: var(--fs-sm);
  }
  .views button.on {
    background: var(--card);
    color: var(--text);
    box-shadow: 0 1px 3px rgb(0 0 0 / 0.25);
  }
  @media (max-width: 1100px) {
    .views span {
      display: none;
    }
  }
  .error {
    color: var(--red);
    background: color-mix(in srgb, var(--red) 10%, transparent);
    border-radius: var(--radius);
    padding: 8px 12px;
  }
  .running {
    display: flex;
    gap: 14px;
    align-items: center;
  }
  .spin.big {
    width: 26px;
    height: 26px;
    border-width: 3px;
  }
  .clean {
    display: flex;
    gap: 12px;
    align-items: center;
    border: 1px solid color-mix(in srgb, var(--accent) 35%, transparent);
    background: color-mix(in srgb, var(--accent) 8%, var(--card));
    border-radius: var(--radius);
    padding: 8px 10px 8px 12px;
  }
  .clean .grow {
    display: flex;
    gap: 6px;
    align-items: baseline;
    flex-wrap: wrap;
  }
  .ico {
    width: 32px;
    height: 32px;
    border-radius: 9px;
    background: var(--accent-soft);
    display: grid;
    place-items: center;
  }
  .crumbs {
    display: flex;
    align-items: center;
    gap: 2px;
    flex-wrap: wrap;
    min-width: 0;
  }
  .crumbs button {
    color: var(--weak);
    padding: 2px 5px;
  }
  .crumbs .here {
    color: var(--text);
    font-weight: 600;
  }
  .body {
    flex: 1 1 0;
    min-height: 400px;
    display: flex;
    gap: 12px;
  }
  .main {
    flex: 1;
    min-width: 0;
    display: flex;
    flex-direction: column;
  }
  .map {
    flex: 1;
    display: flex;
    flex-direction: column;
    padding: 6px;
  }
  .fill {
    flex: 1;
    height: 100%;
  }
  .pad {
    padding: 12px;
  }
  .empty {
    flex: 1;
    justify-content: center;
  }
</style>
