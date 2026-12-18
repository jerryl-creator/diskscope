<script lang="ts">
  // Top of the middle pane: the drive with its health, the drive's pages,
  // and the page's sub-pages.
  import type { Drive } from '../lib/api';
  import { app, PAGES, SUBS, title, type Tab } from '../lib/state.svelte';
  import { human, statusColor } from '../lib/format';
  import { t } from '../lib/i18n';
  import Icon from './Icon.svelte';

  let { drive, tab }: { drive: Drive; tab: Tab } = $props();
  const h = $derived(app.health[drive.name]);
  const subs = $derived(SUBS[tab] ?? []);
  const cur = $derived(app.subOf(tab));
</script>

<header>
  <div class="who">
    <Icon name={drive.removable ? 'USB' : 'HARD_DRIVE'} size={20} color="var(--accent)" />
    <h1 class="ell">{title(drive)}</h1>
    {#if typeof h === 'object'}
      <span class="pill" style:--c={statusColor(h.status)}><span class="dot" style:--c={statusColor(h.status)}></span>{h.status_text}</span>
    {:else if h}
      <span class="pill" title={h}><Icon name="LOCK_SIMPLE" size={11} /> {t('Health needs admin')}</span>
    {:else}
      <span class="pill"><span class="spin tiny"></span> {t('Reading health…')}</span>
    {/if}
    {#if drive.is_system}<span class="pill" style:--c="var(--accent)">{t('system')}</span>{/if}
    <span class="weak small ell meta">{drive.name} · {human(drive.size)} · {drive.kind}{drive.bus ? ` · ${drive.bus}` : ''}</span>
    <span class="grow"></span>
    <button class="ghost small" class:on={app.inspectorOpen} title={t('Details')} onclick={() => (app.inspectorOpen = !app.inspectorOpen)}><Icon name="SIDEBAR_SIMPLE" size={15} /></button>
  </div>
  <div class="tabs" role="tablist">
    {#each PAGES as [id, icon, label]}
      <button role="tab" aria-selected={tab === id} class:on={tab === id} onclick={() => app.open(id)}><Icon name={icon} size={14} /> {t(label)}</button>
    {/each}
  </div>
  {#if subs.length}
    <div class="subs" role="tablist">
      {#each subs as [id, icon, label]}
        <button role="tab" aria-selected={cur === id} class="chip" class:on={cur === id} onclick={() => app.open(tab, id)}><Icon name={icon} size={13} /> {t(label)}</button>
      {/each}
    </div>
  {/if}
</header>

<style>
  header {
    flex: none;
    padding: 12px 22px 0;
    border-bottom: 1px solid var(--line);
    background: var(--bg);
  }
  .who {
    display: flex;
    align-items: center;
    gap: 9px;
    min-width: 0;
    white-space: nowrap;
  }
  .who > :global(*) {
    flex: none;
  }
  .who .meta {
    flex: 0 1 auto;
  }
  .who .grow {
    flex: 1 1 0;
  }
  h1 {
    font-size: var(--fs-lg);
    font-weight: 650;
    max-width: 340px;
  }
  .tiny {
    width: 9px;
    height: 9px;
    border-width: 1.5px;
  }
  .on:not(.chip) {
    color: var(--accent);
  }
  .tabs {
    display: flex;
    gap: 2px;
    margin-top: 10px;
    overflow-x: auto;
    scrollbar-width: none;
  }
  .tabs button {
    background: none;
    border: none;
    border-radius: 0;
    color: var(--weak);
    padding: 7px 12px 9px;
    border-bottom: 2px solid transparent;
  }
  .tabs button:hover {
    color: var(--text);
  }
  .tabs button.on {
    color: var(--text);
    border-bottom-color: var(--accent);
  }
  .tabs button.on :global(.ph) {
    color: var(--accent);
  }
  .subs {
    display: flex;
    gap: 6px;
    flex-wrap: wrap;
    padding: 10px 0;
    border-top: 1px solid var(--line);
  }
</style>
