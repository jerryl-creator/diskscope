<script lang="ts">
  import { onDestroy } from 'svelte';
  import { recApi } from '../../lib/api';
  import { GREEN, RED } from '../../lib/format';
  import { t, tf } from '../../lib/i18n';
  import Icon from '../../components/Icon.svelte';
  import Callout from '../../components/Callout.svelte';

  let path = $state('');
  let extras = $state<string[]>([]);
  let running = $state(false);
  let saved = $state<string | null>(null);
  let error = $state<string | null>(null);
  recApi.reportInfo().then(([p, e]) => ((path = p), (extras = e)));

  async function create() {
    error = null;
    saved = null;
    try {
      await recApi.reportStart(path);
      running = true;
    } catch (e) {
      error = String(e);
    }
  }
  const timer = setInterval(async () => {
    if (!running) return;
    const s = await recApi.reportStatus();
    if (s && !s.running) {
      running = false;
      saved = s.path;
      error = s.error;
      // The next report gets a fresh name.
      if (s.path) recApi.reportInfo().then(([p]) => (path = p));
    }
  }, 400);
  onDestroy(() => clearInterval(timer));
</script>

<div class="card">
  <p class="weak">{t("One HTML file with every drive's health, details and storage map, to keep or send to someone helping you. It also has the SMART attributes and the scans run in this session. It includes serial numbers; share it only with people you trust.")}</p>
  <div class="row"><span>{t('Save as')}</span><input type="text" class="grow" bind:value={path} /></div>
  {#if extras.length}<p class="weak small">{tf('Also includes: {}', extras.join(', '))}</p>{/if}
  <div class="row">
    {#if running}<span class="weak">{t('Reading every drive…')}</span>
    {:else}<button class="primary" onclick={create}><Icon name="CLIPBOARD_TEXT" /> {t('Create report')}</button>{/if}
  </div>
  {#if saved}
    <Callout color={GREEN} icon="CHECK_CIRCLE" title={t('Report saved')} body={saved}>
      <button onclick={() => recApi.revealFile(saved!)}><Icon name="FOLDER_OPEN" /> {t('Show in file manager')}</button>
    </Callout>
  {/if}
  {#if error}<Callout color={RED} icon="X_CIRCLE" title={t("Couldn't create the report")} body={error} />{/if}
</div>

<style>
  .card > p:first-child {
    margin-top: 0;
  }
  .row {
    display: flex;
    gap: 10px;
    align-items: center;
    margin: 10px 0;
  }
  .grow {
    flex: 1;
  }
</style>
