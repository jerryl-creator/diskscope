<script lang="ts">
  // Which drive the pages show: a button with the drive, and a list of
  // all drives with health and free space to pick from.
  import { app, title, usage } from '../lib/state.svelte';
  import { fillColor, human, statusColor } from '../lib/format';
  import { t, tf } from '../lib/i18n';
  import Icon from './Icon.svelte';

  const d = $derived(app.drive);
  const status = (name: string) => {
    const h = app.health[name];
    return typeof h === 'object' ? h.status : undefined;
  };
  const statusText = (name: string) => {
    const h = app.health[name];
    return typeof h === 'object' ? h.status_text : h ? t('Health needs admin') : t('Reading health…');
  };

  function refresh() {
    app.loadDrives().then(() => app.drives.forEach((x) => app.loadHealth(x.name, true)));
  }

  function toggle(e: MouseEvent) {
    e.stopPropagation();
    app.switcherOpen = !app.switcherOpen;
    app.settingsOpen = false;
  }
</script>

<svelte:window onclick={() => (app.switcherOpen = false)} onkeydown={(e) => e.key === 'Escape' && (app.switcherOpen = false)} />

<div class="wrap">
  <button class="current" class:open={app.switcherOpen} onclick={toggle} aria-haspopup="listbox" aria-expanded={app.switcherOpen}>
    {#if d}
      <Icon name={d.removable ? 'USB' : 'HARD_DRIVE'} size={18} />
      <span class="dot" style:--c={statusColor(status(d.name))} title={statusText(d.name)}></span>
      <span class="name ell">{title(d)}</span>
      <span class="weak small">{human(d.size)}</span>
    {:else}
      <Icon name="HARD_DRIVE" size={18} />
      <span class="weak">{app.driveError ? t('No drives') : t('Drives')}</span>
    {/if}
    <Icon name="CARET_DOWN" size={12} color="var(--weak)" />
  </button>

  {#if app.switcherOpen}
    <!-- svelte-ignore a11y_click_events_have_key_events, a11y_no_static_element_interactions -->
    <div class="pop" onclick={(e) => e.stopPropagation()}>
      <div class="head">
        <span class="label">{t('Drives')}</span>
        <button class="plain" title={t('Refresh')} onclick={refresh}><Icon name="ARROW_CLOCKWISE" size={14} /></button>
      </div>
      <div class="list scroll" role="listbox">
        {#each app.drives as x, i (x.name)}
          {@const u = usage(x)}
          <button role="option" aria-selected={app.sel === i} class="item" class:on={app.sel === i && app.place === 'drive'} onclick={() => app.pickDrive(i)}>
            <Icon name={x.removable ? 'USB' : 'HARD_DRIVE'} size={22} color={app.sel === i ? 'var(--accent)' : undefined} />
            <div class="text">
              <div class="row nowrap">
                <strong class="ell">{title(x)}</strong>
                {#if x.is_system}<span class="pill" style:--c="var(--accent)">{t('system')}</span>{/if}
              </div>
              <span class="weak small row nowrap">
                <span class="dot" style:--c={statusColor(status(x.name))}></span>
                <span class="ell">{statusText(x.name)} · {x.name} · {human(x.size)} · {x.kind}</span>
              </span>
              {#if u.cap > 0}
                <div class="progress"><div style:width="{(u.used / u.cap) * 100}%" style:--c={fillColor(u.used / u.cap)}></div></div>
                <span class="weak xsmall">{tf('{} free of {}', human(u.cap - u.used), human(u.cap))}</span>
              {/if}
            </div>
          </button>
        {/each}
        {#if app.driveError}<p class="err small">{app.driveError}</p>{/if}
      </div>
    </div>
  {/if}
</div>

<style>
  .wrap {
    position: relative;
  }
  .current {
    max-width: 300px;
    background: var(--raised);
    gap: 8px;
  }
  .current.open {
    border-color: color-mix(in srgb, var(--accent) 50%, transparent);
  }
  .name {
    font-weight: 600;
  }
  .pop {
    position: absolute;
    top: calc(100% + 8px);
    left: 0;
    z-index: 40;
    width: 380px;
    background: var(--card);
    border: 1px solid var(--border);
    border-radius: var(--radius-lg);
    box-shadow: var(--shadow-pop);
    padding: 8px;
    animation: pop 0.14s var(--ease);
  }
  @keyframes pop {
    from {
      opacity: 0;
      transform: translateY(-4px);
    }
  }
  .head {
    display: flex;
    justify-content: space-between;
    align-items: center;
    padding: 4px 8px 6px;
  }
  .list {
    display: flex;
    flex-direction: column;
    gap: 2px;
    max-height: min(70vh, 560px);
  }
  .item {
    background: none;
    border-color: transparent;
    align-items: flex-start;
    text-align: left;
    gap: 12px;
    padding: 10px;
    white-space: normal;
  }
  .item:hover {
    background: var(--hover);
  }
  .item.on {
    background: var(--accent-soft);
  }
  .text {
    flex: 1;
    min-width: 0;
    display: flex;
    flex-direction: column;
    gap: 4px;
  }
  .progress {
    height: 5px;
    margin-top: 2px;
  }
  .err {
    color: var(--red);
    padding: 0 8px;
  }
</style>
