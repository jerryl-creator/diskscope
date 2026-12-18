<script lang="ts">
  // Every drive: a summary, then a card per drive.
  import { app, usage } from '../lib/state.svelte';
  import { human, RED, YELLOW, GREEN } from '../lib/format';
  import { t, tf } from '../lib/i18n';
  import Icon from '../components/Icon.svelte';
  import DriveCard from '../components/DriveCard.svelte';

  const total = $derived(app.drives.reduce((a, d) => a + d.size, 0));
  const summary = $derived.by(() => {
    let bad = 0, warn = 0, known = 0;
    for (const d of app.drives) {
      const h = app.health[d.name];
      if (typeof h === 'object') {
        known++;
        if (h.status === 'failing') bad++;
        if (h.status === 'warning') warn++;
      }
    }
    const n = app.drives.length;
    if (bad) return { color: RED, icon: 'X_CIRCLE', title: tf('{} drive(s) failing', bad) };
    if (warn) return { color: YELLOW, icon: 'WARNING', title: tf('{} drive(s) need attention', warn) };
    if (known === n && n) return { color: GREEN, icon: 'SHIELD_CHECK', title: n === 1 ? t('Your drive is OK') : tf('{} drives OK', n) };
    return { color: 'var(--accent)', icon: 'HARD_DRIVES', title: tf('{} drive(s)', n) };
  });
  const vol = $derived(app.drives.map(usage).reduce((a, u) => ({ used: a.used + u.used, cap: a.cap + u.cap }), { used: 0, cap: 0 }));
</script>

<div class="section-head head">
  <div class="grow">
    <h1>{t('All drives')}</h1>
    <p class="weak">{tf('{} drive(s) · {} total', app.drives.length, human(total))}</p>
  </div>
  <button onclick={() => app.loadDrives().then(() => app.drives.forEach((d) => app.loadHealth(d.name, true)))}><Icon name="ARROW_CLOCKWISE" /> {t('Refresh')}</button>
</div>

<div class="hero" style:--c={summary.color}>
  <Icon name={summary.icon} size={28} color={summary.color} />
  <div>
    <h2>{summary.title}</h2>
    {#if vol.cap > 0}<p class="weak small">{tf('{} free of {} on mounted volumes.', human(vol.cap - vol.used), human(vol.cap))}</p>{/if}
  </div>
</div>

{#if app.driveError}<p class="err">{app.driveError}</p>{/if}

<div class="grid">
  {#each app.drives as d, i (d.name)}
    <DriveCard drive={d} index={i} />
  {/each}
</div>

<style>
  .head {
    margin-bottom: 16px;
  }
  h1 {
    font-size: var(--fs-2xl);
    font-weight: 650;
    letter-spacing: -0.01em;
  }
  .hero {
    display: flex;
    gap: 14px;
    align-items: center;
    padding: 14px 18px;
    border-radius: var(--radius-lg);
    border: 1px solid color-mix(in srgb, var(--c) 35%, transparent);
    background: color-mix(in srgb, var(--c) 9%, var(--card));
    margin-bottom: 18px;
  }
  h2 {
    font-size: var(--fs-lg);
    font-weight: 650;
  }
  .err {
    color: var(--red);
  }
  .grid {
    display: grid;
    grid-template-columns: repeat(auto-fill, minmax(380px, 1fr));
    gap: 14px;
  }
</style>
