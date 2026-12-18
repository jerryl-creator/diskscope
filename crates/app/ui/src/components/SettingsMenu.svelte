<script lang="ts">
  // Theme and language, from the gear in the top bar.
  import { app } from '../lib/state.svelte';
  import { t } from '../lib/i18n';
  import Icon from './Icon.svelte';

  const THEMES = ['aurora', 'midnight', 'graphite', 'ocean', 'forest', 'ember', 'frost', 'sand', 'mint', 'paper', 'high-contrast'];
  const label = (s: string) => s.replace(/-/g, ' ').replace(/^./, (c) => c.toUpperCase());

  function toggle(e: MouseEvent) {
    e.stopPropagation();
    app.settingsOpen = !app.settingsOpen;
  }
</script>

<svelte:window onclick={() => (app.settingsOpen = false)} onkeydown={(e) => e.key === 'Escape' && (app.settingsOpen = false)} />

<div class="wrap">
  <button class="ghost gear" class:on={app.settingsOpen} title={t('Settings')} onclick={toggle}><Icon name="GEAR_SIX" size={16} /> {t('Settings')}</button>
  {#if app.settingsOpen}
    <!-- svelte-ignore a11y_click_events_have_key_events, a11y_no_static_element_interactions -->
    <div class="pop" onclick={(e) => e.stopPropagation()}>
      <span class="label"><Icon name="PALETTE" size={12} /> {t('Theme')}</span>
      <div class="themes">
        {#each THEMES as th}
          <button class="swatch" class:on={app.theme === th} data-theme={th} title={label(th)} onclick={() => app.setTheme(th)}>
            <span class="chip-bg"><i style:background="var(--accent)"></i><i style:background="var(--cat-1)"></i></span>
            <span class="small">{label(th)}</span>
          </button>
        {/each}
      </div>

      <span class="label">{t('Language')}</span>
      <div class="langs">
        {#each app.info?.langs ?? [] as [code, name]}
          <button class="chip" class:on={app.info?.lang === code} onclick={() => app.setLanguage(code)}>{name}</button>
        {/each}
      </div>

      <p class="weak xsmall ver">DiskSight {app.info?.version}</p>
    </div>
  {/if}
</div>

<style>
  .wrap {
    position: relative;
  }
  .gear {
    width: 100%;
    justify-content: flex-start;
  }
  .gear.on {
    color: var(--accent);
    background: var(--accent-soft);
  }
  .pop {
    position: absolute;
    left: 0;
    bottom: calc(100% + 8px);
    z-index: 40;
    width: 340px;
    background: var(--card);
    border: 1px solid var(--border);
    border-radius: var(--radius-lg);
    box-shadow: var(--shadow-pop);
    padding: 14px;
    display: flex;
    flex-direction: column;
    gap: 10px;
    animation: pop 0.14s var(--ease);
  }
  @keyframes pop {
    from {
      opacity: 0;
      transform: translateY(4px);
    }
  }
  .themes {
    display: grid;
    grid-template-columns: 1fr 1fr;
    gap: 6px;
  }
  /* Each swatch is drawn in its own theme's colours. */
  .swatch {
    background: var(--bg);
    color: var(--text);
    border-color: var(--border);
    justify-content: flex-start;
    padding: 6px 8px;
  }
  .swatch.on {
    outline: 2px solid var(--accent);
    outline-offset: 1px;
  }
  .chip-bg {
    display: inline-flex;
    gap: 2px;
    padding: 3px;
    border-radius: 6px;
    background: var(--card);
  }
  .chip-bg i {
    width: 10px;
    height: 10px;
    border-radius: 3px;
  }
  .langs {
    display: flex;
    flex-wrap: wrap;
    gap: 6px;
  }
  .ver {
    text-align: right;
  }
</style>
