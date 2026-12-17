<script lang="ts">
  // A mounted volume to test on, or any folder typed by hand.
  import type { Vol } from '../lib/api';
  import { t } from '../lib/i18n';
  let { vols, sel = $bindable(), custom = $bindable(), disabled = false }: { vols: Vol[]; sel: number; custom: string; disabled?: boolean } = $props();
</script>

<div class="pick">
  <label>
    <span>{t('Drive')}</span>
    <select bind:value={sel} {disabled} onchange={() => (custom = '')}>
      {#if !vols.length}<option value={0}>{t('no mounted drive')}</option>{/if}
      {#each vols as v, i}<option value={i}>{v.label}</option>{/each}
    </select>
  </label>
  <label>
    <span>{t('or folder')}</span>
    <input type="text" bind:value={custom} {disabled} placeholder={t('any folder on the drive to test')} />
  </label>
</div>

<style>
  .pick {
    display: grid;
    gap: 8px;
    margin: 10px 0;
  }
  label {
    display: grid;
    grid-template-columns: 90px minmax(0, 520px);
    align-items: center;
    gap: 10px;
  }
  span {
    color: var(--weak);
  }
</style>
