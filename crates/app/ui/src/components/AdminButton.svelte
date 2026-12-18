<script lang="ts">
  // "Restart as administrator", for pages that need raw disk access.
  import { healthApi } from '../lib/api';
  import { app } from '../lib/state.svelte';
  import { t } from '../lib/i18n';
  import Icon from './Icon.svelte';

  let busy = $state(false);
  let error = $state<string | null>(null);

  async function go() {
    busy = true;
    error = null;
    try {
      await healthApi.restartAsAdmin(app.tab);
    } catch (e) {
      error = String(e);
    }
    busy = false;
  }
</script>

{#if app.info?.elevated === false}
  <div class="admin">
    <button class="warn" disabled={busy} onclick={go} title={t('Opens a new window with administrator rights on the same page')}>
      <Icon name="SHIELD_CHECK" />
      {busy ? t('Waiting for the password…') : t('Restart as administrator')}
    </button>
    {#if error}<span class="small err">{error}</span>{/if}
  </div>
{/if}

<style>
  .admin {
    display: flex;
    flex-direction: column;
    gap: 4px;
    align-items: flex-start;
  }
  .warn {
    color: var(--yellow);
    border-color: color-mix(in srgb, var(--yellow) 50%, transparent);
    background: color-mix(in srgb, var(--yellow) 10%, var(--card));
  }
  .err {
    color: var(--red);
    white-space: pre-wrap;
  }
</style>
