<script lang="ts">
  // The window's one bar: logo, which drive, its pages, and the places
  // that aren't one drive (all drives, any folder), then settings.
  import { app, PAGES } from '../lib/state.svelte';
  import { t } from '../lib/i18n';
  import Icon from './Icon.svelte';
  import DriveSwitcher from './DriveSwitcher.svelte';
  import SettingsMenu from './SettingsMenu.svelte';

  function page(id: (typeof PAGES)[number][0]) {
    app.place = 'drive';
    app.tab = id;
  }
</script>

<header>
  <div class="logo" title="DiskSight {app.info?.version ?? ''}">
    <Icon name="HARD_DRIVES" size={20} color="var(--accent)" />
    <span>DiskSight</span>
  </div>

  <DriveSwitcher />

  <div class="pages" role="tablist">
    {#each PAGES as [id, icon, label]}
      {@const on = app.place === 'drive' && app.tab === id}
      <button role="tab" aria-selected={on} class:on disabled={!app.drive} onclick={() => page(id)}>
        <Icon name={icon} size={15} />
        <span>{t(label)}</span>
      </button>
    {/each}
  </div>

  <div class="grow"></div>

  <nav class="places">
    <button class="ghost" class:on={app.place === 'all'} title={t('All drives')} onclick={() => (app.place = 'all')}>
      <Icon name="SQUARES_FOUR" size={16} /><span>{t('All drives')}</span>
    </button>
    <button class="ghost" class:on={app.place === 'folders'} title={t('Folders')} onclick={() => (app.place = 'folders')}>
      <Icon name="FOLDER_OPEN" size={16} /><span>{t('Folders')}</span>
    </button>
  </nav>

  {#if app.info?.elevated}
    <span class="pill" style:--c="var(--yellow)" title={t('Administrator')}><Icon name="CROWN_SIMPLE" size={12} /> {t('Administrator')}</span>
  {/if}
  <SettingsMenu />
</header>

<style>
  header {
    display: flex;
    align-items: center;
    gap: 10px;
    height: 54px;
    padding: 0 14px;
    background: var(--sidebar);
    border-bottom: 1px solid var(--line);
    flex: none;
  }
  .logo {
    display: flex;
    align-items: center;
    gap: 8px;
    font-weight: 700;
    font-size: 15px;
    letter-spacing: -0.01em;
    padding-right: 4px;
  }
  .pages,
  .places {
    display: flex;
    gap: 2px;
    min-width: 0;
  }
  .pages {
    margin-left: 6px;
    padding-left: 12px;
    border-left: 1px solid var(--line);
    overflow-x: auto;
    scrollbar-width: none;
  }
  .pages button,
  .places button {
    background: none;
    border-color: transparent;
    color: var(--weak);
    padding: 6px 11px;
    position: relative;
  }
  .pages button:hover:not(:disabled),
  .places button:hover {
    color: var(--text);
    background: var(--hover);
  }
  .pages button.on,
  .places button.on {
    color: var(--text);
    background: var(--accent-soft);
  }
  .pages button.on :global(.ph),
  .places button.on :global(.ph) {
    color: var(--accent);
  }
  .pages {
    flex: none;
  }
  /* Narrow windows: icons only. */
  @media (max-width: 1420px) {
    .places span {
      display: none;
    }
  }
  @media (max-width: 1060px) {
    .logo span,
    .pages span {
      display: none;
    }
  }
</style>
