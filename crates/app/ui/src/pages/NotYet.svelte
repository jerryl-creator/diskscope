<script lang="ts">
  // A page still to be ported from the egui app.
  import { t } from '../lib/i18n';
  import Icon from '../components/Icon.svelte';

  let { name }: { name: string } = $props();
</script>

<div class="empty">
  <Icon name="SPARKLE" size={40} color="var(--weak)" />
  <h2>{name}</h2>
  <p class="weak">{t('This page is not in the new interface yet. It works in DiskSight (disksight-gui) meanwhile.')}</p>
</div>

<style>
  .empty {
    display: flex;
    flex-direction: column;
    align-items: center;
    text-align: center;
    padding-top: 80px;
    gap: 6px;
  }
  h2 {
    margin: 6px 0 0;
  }
</style>
