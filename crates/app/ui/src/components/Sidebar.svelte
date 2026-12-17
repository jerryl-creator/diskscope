<script lang="ts">
  // The left column: drives with health and free space, then the places
  // that aren't one drive.
  import { app, title, usage, type Place } from '../lib/state.svelte';
  import { fillColor, human, statusColor } from '../lib/format';
  import { t, tf } from '../lib/i18n';
  import Icon from './Icon.svelte';

  const more: [Place, string, string][] = [
    ['all', 'SQUARES_FOUR', 'All drives'],
    ['folders', 'FOLDER_OPEN', 'Folders'],
    ['recovery', 'LIFEBUOY', 'Recovery tools'],
  ];

  function refresh() {
    app.loadDrives().then(() => app.drives.forEach((d) => app.loadHealth(d.name, true)));
  }
</script>

<nav>
  <div class="logo"><Icon name="HARD_DRIVES" size={22} color="var(--accent)" /> DiskSight</div>

  <div class="head">
    <span>{t('Drives')}</span>
    <button class="plain" title={t('Refresh')} onclick={refresh}><Icon name="ARROW_CLOCKWISE" size={13} /></button>
  </div>
  <div class="list scroll">
    {#each app.drives as d, i (d.name)}
      {@const u = usage(d)}
      {@const h = app.health[d.name]}
      {@const status = typeof h === 'object' ? h.status : undefined}
      <button class="drive" class:on={app.place === 'drive' && app.sel === i} onclick={() => app.pickDrive(i)}>
        <div class="row">
          <Icon name={d.removable ? 'USB' : 'HARD_DRIVE'} size={20} />
          <div class="text">
            <strong>{title(d)}</strong>
            <span class="weak small">
              <i class="dot" style:background={statusColor(status)} title={typeof h === 'object' ? h.status_text : h ?? t('Reading health…')}></i>
              {human(d.size)} · {d.kind}
            </span>
          </div>
        </div>
        {#if u.cap > 0}
          <div class="meter"><div style:width="{(u.used / u.cap) * 100}%" style:background={fillColor(u.used / u.cap)}></div></div>
          <span class="weak small">{tf('{} free of {}', human(u.cap - u.used), human(u.cap))}</span>
        {/if}
      </button>
    {/each}
    {#if app.driveError}<p class="err small">{app.driveError}</p>{/if}
  </div>

  <div class="head"><span>{t('More')}</span></div>
  {#each more as [place, icon, label]}
    <button class="item" class:on={app.place === place} onclick={() => (app.place = place)}>
      <Icon name={icon} size={18} />
      {t(label)}
    </button>
  {/each}

  <div class="grow"></div>
  <div class="user small weak">
    {#if app.info?.elevated}
      <Icon name="CROWN_SIMPLE" color="#e8a317" /> {t('Administrator')}
    {:else if app.info?.elevated === false}
      <Icon name="USER_CIRCLE" /> {t('Normal user')}
    {/if}
  </div>
</nav>

<style>
  nav {
    width: 256px;
    flex: none;
    background: var(--sidebar);
    border-right: 1px solid color-mix(in srgb, var(--border) 60%, transparent);
    display: flex;
    flex-direction: column;
    padding: 16px 12px;
    gap: 4px;
  }
  .logo {
    display: flex;
    align-items: center;
    gap: 10px;
    font-size: 19px;
    font-weight: 600;
    padding: 2px 6px 14px;
  }
  .head {
    display: flex;
    justify-content: space-between;
    align-items: center;
    font-size: 12px;
    font-weight: 600;
    color: var(--weak);
    padding: 8px 6px 4px;
  }
  .list {
    display: flex;
    flex-direction: column;
    gap: 8px;
    max-height: 60%;
    padding: 2px;
  }
  .drive {
    flex-direction: column;
    align-items: stretch;
    text-align: left;
    gap: 6px;
    padding: 10px 12px;
    border-radius: 14px;
    background: transparent;
    border-color: color-mix(in srgb, var(--border) 50%, transparent);
  }
  .drive:hover {
    background: var(--track);
  }
  .drive.on {
    background: var(--accent-soft);
    border-color: color-mix(in srgb, var(--accent) 45%, transparent);
  }
  .drive.on :global(.ph) {
    color: var(--accent);
  }
  .row {
    display: flex;
    gap: 10px;
    align-items: center;
  }
  .text {
    display: flex;
    flex-direction: column;
    min-width: 0;
  }
  strong {
    white-space: nowrap;
    overflow: hidden;
    text-overflow: ellipsis;
    font-weight: 600;
  }
  .dot {
    display: inline-block;
    width: 8px;
    height: 8px;
    border-radius: 50%;
    margin-right: 3px;
  }
  .meter {
    height: 4px;
    border-radius: 2px;
    background: var(--track);
    overflow: hidden;
  }
  .meter div {
    height: 100%;
    border-radius: 2px;
    transition: width 0.6s var(--ease);
  }
  .item {
    background: none;
    border: none;
    justify-content: flex-start;
    padding: 9px 12px;
    border-radius: 12px;
    gap: 12px;
  }
  .item:hover {
    background: var(--track);
  }
  .item.on {
    background: var(--accent-soft);
    color: var(--accent);
  }
  .grow {
    flex: 1;
  }
  .user {
    display: flex;
    gap: 6px;
    align-items: center;
    padding: 6px;
  }
  .err {
    color: #ef4b4b;
  }
</style>
