<script lang="ts">
  import { app, usage } from '../lib/state.svelte';
  import { human } from '../lib/format';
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
    if (bad) return { color: '#ef4b4b', icon: 'X_CIRCLE', title: tf('{} drive(s) failing', bad) };
    if (warn) return { color: '#e8a317', icon: 'WARNING', title: tf('{} drive(s) need attention', warn) };
    if (known === n && n) return { color: 'var(--accent)', icon: 'HARD_DRIVES', title: n === 1 ? t('Your drive is OK') : tf('{} drives OK', n) };
    return { color: 'var(--accent)', icon: 'HARD_DRIVES', title: tf('{} drive(s)', n) };
  });
  const vol = $derived(app.drives.map(usage).reduce((a, u) => ({ used: a.used + u.used, cap: a.cap + u.cap }), { used: 0, cap: 0 }));
</script>

<h1><Icon name="HOUSE" size={24} color="var(--accent)" /> {t('Overview')}</h1>
<p class="weak">{tf('{} drive(s) · {} total', app.drives.length, human(total))}</p>

<div class="card hero" style:--c={summary.color}>
  <Icon name={summary.icon} size={34} color={summary.color} />
  <div>
    <h2>{summary.title}</h2>
    {#if vol.cap > 0}<p class="weak">{tf('{} free of {} on mounted volumes.', human(vol.cap - vol.used), human(vol.cap))}</p>{/if}
  </div>
</div>

<div class="grid">
  {#each app.drives as d, i (d.name)}
    <DriveCard drive={d} index={i} />
  {/each}
</div>

<style>
  h1 {
    display: flex;
    gap: 10px;
    align-items: center;
    font-size: 22px;
    margin: 0;
  }
  .hero {
    display: flex;
    gap: 16px;
    align-items: center;
    margin: 14px 0 18px;
    background: color-mix(in srgb, var(--c) 12%, var(--card));
  }
  h2 {
    margin: 0;
    font-size: 19px;
  }
  .hero p {
    margin: 2px 0 0;
  }
  .grid {
    display: grid;
    grid-template-columns: repeat(auto-fill, minmax(440px, 1fr));
    gap: 16px;
  }
</style>
