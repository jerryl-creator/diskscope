<script lang="ts">
  // Under the top bar: the drive in view with its health, and the page's
  // sub-menu (Health: SMART, History…) when it has one.
  import type { Drive } from '../lib/api';
  import { app, SUBS, title, type Tab } from '../lib/state.svelte';
  import { human, statusColor } from '../lib/format';
  import { t } from '../lib/i18n';
  import Icon from './Icon.svelte';

  let { drive, tab }: { drive: Drive; tab: Tab } = $props();
  const h = $derived(app.health[drive.name]);
  const subs = $derived(SUBS[tab] ?? []);
  const cur = $derived(app.subOf(tab));
</script>

<div class="bar">
  <div class="who" class:crowded={subs.length > 4}>
    <h1 class="ell">{title(drive)}</h1>
    {#if typeof h === 'object'}
      <span class="pill" style:--c={statusColor(h.status)}><span class="dot" style:--c={statusColor(h.status)}></span>{h.status_text}</span>
    {:else if h}
      <span class="pill" title={h}><Icon name="LOCK_SIMPLE" size={11} /> {t('Health needs admin')}</span>
    {:else}
      <span class="pill"><span class="spin small-spin"></span> {t('Reading health…')}</span>
    {/if}
    {#if drive.is_system}<span class="pill" style:--c="var(--accent)">{t('system')}</span>{/if}
    <span class="weak small">{drive.name} · {human(drive.size)} · {drive.kind}</span>
  </div>
  {#if subs.length}
    <div class="subs" role="tablist">
      {#each subs as [id, icon, label]}
        <button role="tab" aria-selected={cur === id} class:on={cur === id} onclick={() => (app.subs[tab] = id)}>
          <Icon name={icon} size={14} />
          {t(label)}
        </button>
      {/each}
    </div>
  {/if}
</div>

<style>
  .bar {
    display: flex;
    align-items: center;
    gap: 24px;
    padding: 10px 28px 0;
    border-bottom: 1px solid var(--line);
    background: color-mix(in srgb, var(--sidebar) 50%, var(--bg));
    flex: none;
    min-height: 50px;
  }
  .who {
    display: flex;
    align-items: center;
    gap: 10px;
    min-width: 0;
    flex: 1 1 auto;
    padding-bottom: 10px;
    overflow: hidden;
    white-space: nowrap;
  }
  .who > :global(*) {
    flex: none;
  }
  .who .weak {
    flex: 0 1 auto;
    overflow: hidden;
    text-overflow: ellipsis;
  }
  h1 {
    font-size: var(--fs-lg);
    font-weight: 650;
    max-width: 360px;
    overflow: hidden;
    text-overflow: ellipsis;
  }
  /* A page with a long sub-menu: the drive's details give way. */
  @media (max-width: 1300px) {
    .who.crowded .weak {
      display: none;
    }
  }
  .small-spin {
    width: 10px;
    height: 10px;
    border-width: 1.5px;
  }
  .subs {
    display: flex;
    gap: 2px;
    margin-left: auto;
    align-self: flex-end;
    flex: none;
    overflow-x: auto;
    scrollbar-width: none;
  }
  .subs button {
    background: none;
    border: none;
    border-radius: 0;
    color: var(--weak);
    padding: 8px 12px 12px;
    border-bottom: 2px solid transparent;
    min-height: 0;
  }
  .subs button:hover {
    color: var(--text);
  }
  .subs button.on {
    color: var(--text);
    border-bottom-color: var(--accent);
  }
  .subs button.on :global(.ph) {
    color: var(--accent);
  }
</style>
