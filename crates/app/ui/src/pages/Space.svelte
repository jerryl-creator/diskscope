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
    <Icon name="FOLDER_SIMPLE" size={40} color="var(--weak)" />
    <p class="weak">{t('Nothing on this drive is mounted, so there are no folders to look into.')}</p>
  </div>
{:else}
  <div class="page">
    <p class="weak intro">{t('What is using the space, largest first.')}</p>
    <form class="bar" onsubmit={(e) => { e.preventDefault(); space.scan(space.input, drive?.name ?? null); }}>
      <button type="button" title={t('Up')} disabled={!space.path.length} onclick={() => space.up()}><Icon name="ARROW_UP" /></button>
      <input bind:value={space.input} spellcheck="false" />
      {#if st?.running}
        <button type="button" onclick={() => spaceApi.cancel()}><Icon name="STOP" /> {t('Cancel')}</button>
      {:else}
        <button type="submit" class="primary"><Icon name="MAGNIFYING_GLASS" /> {t('Scan')}</button>
      {/if}
    </form>

    {#if space.error || st?.error}<div class="error">{space.error ?? st?.error}</div>{/if}

    {#if st?.running}
      <div class="running">
        <div class="spin"></div>
        <div>
          <strong>{t('Scanning…')}</strong>
          <div class="weak">{tf('{} files · {}', thousands(st.files), human(st.bytes))}</div>
        </div>
      </div>
    {:else if f}
      {#if space.suggestions.length}
        <div class="clean">
          <Icon name="BROOM" size={20} color="var(--accent)" />
          <strong>{tf('{} can be cleaned up', human(cleanable))}</strong>
          <span class="weak">{tf('· {} items: {}', space.suggestions.length, kinds)}</span>
          <span class="grow"></span>
          <button class="primary" onclick={() => (space.cleanupOpen = true)}>{t('Review')}</button>
        </div>
      {/if}

      <div class="head">
        <nav class="crumbs">
          {#each f.crumbs as c, i}
            {#if i}<Icon name="CARET_RIGHT" size={12} color="var(--weak)" />{/if}
            <button class="plain" class:here={i === f.crumbs.length - 1} onclick={() => space.up(f.crumbs.length - 1 - i)}>{c}</button>
          {/each}
          {#if f.partial}<span class="warn small">· {t('some folders unreadable')}</span>{/if}
        </nav>
        <div class="views">
          {#each views as [v, icon, label]}
            <button class:on={space.view === v} onclick={() => (space.view = v)}><Icon name={icon} /> {t(label)}</button>
          {/each}
        </div>
      </div>

      <div class="body">
        <div class="main card" class:flush={space.view === 'treemap'}>
          {#if space.view === 'treemap'}
            <Treemap tiles={f.children} />
          {:else if space.view === 'list'}
            <div class="scroll fill"><FolderList folder={f} /></div>
          {:else}
            <div class="scroll fill"><FilesFinder /></div>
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
      <div class="empty">
        <Icon name="CHART_PIE_SLICE" size={40} color="var(--weak)" />
        <p class="weak">{t('Pick a folder and press Scan to see what fills it.')}</p>
      </div>
    {/if}
  </div>
{/if}

{#if space.confirm}<TrashDialog />{/if}
{#if space.cleanupOpen}<CleanupDialog />{/if}

<style>
  .page {
    display: flex;
    flex-direction: column;
    gap: 12px;
    height: 100%;
  }
  .intro {
    margin: 0;
  }
  .bar {
    display: flex;
    gap: 8px;
  }
  .bar input {
    flex: 1;
    font: inherit;
    color: var(--text);
    background: var(--card);
    border: 1px solid var(--border);
    border-radius: 10px;
    padding: 7px 12px;
  }
  .bar button:disabled {
    opacity: 0.4;
  }
  .error {
    color: #ef4b4b;
    background: color-mix(in srgb, #ef4b4b 12%, transparent);
    border-radius: 10px;
    padding: 8px 12px;
  }
  .running {
    display: flex;
    gap: 14px;
    align-items: center;
    padding: 10px 4px;
  }
  .spin {
    width: 28px;
    height: 28px;
    border-radius: 50%;
    border: 3px solid var(--track);
    border-top-color: var(--accent);
    animation: spin 0.8s linear infinite;
  }
  @keyframes spin {
    to {
      transform: rotate(360deg);
    }
  }
  .clean {
    display: flex;
    gap: 10px;
    align-items: center;
    background: var(--accent-soft);
    border-radius: 14px;
    padding: 8px 14px;
  }
  .grow {
    flex: 1;
  }
  .head {
    display: flex;
    justify-content: space-between;
    align-items: center;
    gap: 12px;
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
    padding: 2px 4px;
  }
  .crumbs .here {
    color: var(--text);
    font-weight: 600;
  }
  .warn {
    color: #e8a317;
  }
  .views {
    display: flex;
    gap: 6px;
  }
  .views button {
    border-radius: 999px;
    background: transparent;
  }
  .views button.on {
    background: var(--accent-soft);
    color: var(--accent);
    border-color: color-mix(in srgb, var(--accent) 50%, transparent);
  }
  .body {
    flex: 1;
    min-height: 380px;
    display: flex;
    gap: 14px;
  }
  .main {
    flex: 1;
    min-width: 0;
    display: flex;
    flex-direction: column;
    padding: 10px;
  }
  .main.flush {
    padding: 8px;
  }
  .fill {
    flex: 1;
    height: 100%;
  }
  .legend {
    display: flex;
    flex-wrap: wrap;
    gap: 6px 16px;
    font-size: 12.5px;
  }
  .legend i {
    display: inline-block;
    width: 10px;
    height: 10px;
    border-radius: 3px;
    margin-right: 6px;
  }
  .empty {
    display: flex;
    flex-direction: column;
    align-items: center;
    padding-top: 80px;
  }
</style>
