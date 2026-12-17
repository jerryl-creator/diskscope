<script lang="ts">
  // Cleanup suggestions as a checklist; trashing goes through the dry run.
  import { space } from '../lib/space.svelte';
  import { human } from '../lib/format';
  import { t, tf } from '../lib/i18n';
  import Dialog from './Dialog.svelte';
  import Icon from './Icon.svelte';

  let checked = $state(space.suggestions.map((_, i) => i));
  const total = $derived(checked.reduce((a, i) => a + (space.suggestions[i]?.size ?? 0), 0));

  function go() {
    const items = checked.map((i) => space.suggestions[i].path);
    space.cleanupOpen = false;
    space.askTrash(items);
  }
</script>

<Dialog onclose={() => (space.cleanupOpen = false)} width={720}>
  <h2><Icon name="BROOM" size={22} color="var(--accent)" /> {t('Cleanup suggestions')}</h2>
  <p class="weak">{t('Caches, temp files, build output and old downloads. Selected items are moved to the trash, so they can be restored.')}</p>
  <div class="list">
    {#each space.suggestions as s, i}
      <label>
        <input type="checkbox" checked={checked.includes(i)} onchange={() => (checked = checked.includes(i) ? checked.filter((x) => x !== i) : [...checked, i])} />
        <div class="what">
          <strong>{s.kind}</strong>
          <span class="weak small path" title={s.full}>{s.full}</span>
          <span class="weak small">{s.why}</span>
        </div>
        <span class="size">{human(s.size)}</span>
      </label>
    {/each}
  </div>
  <div class="row">
    <button onclick={() => (space.cleanupOpen = false)}>{t('Cancel')}</button>
    <button class="primary" disabled={!checked.length} onclick={go}><Icon name="TRASH" /> {tf('Review {} items ({})', checked.length, human(total))}</button>
  </div>
</Dialog>

<style>
  h2 {
    display: flex;
    gap: 10px;
    align-items: center;
    margin: 0 0 6px;
    font-size: 19px;
  }
  .list {
    display: flex;
    flex-direction: column;
    gap: 6px;
    margin: 14px 0;
    max-height: 400px;
    overflow: auto;
  }
  label {
    display: flex;
    gap: 12px;
    align-items: center;
    padding: 8px 12px;
    border-radius: 10px;
    background: var(--bg);
    cursor: pointer;
  }
  .what {
    flex: 1;
    display: flex;
    flex-direction: column;
    min-width: 0;
  }
  .path {
    white-space: nowrap;
    overflow: hidden;
    text-overflow: ellipsis;
  }
  .size {
    font-weight: 600;
  }
  .row {
    display: flex;
    justify-content: flex-end;
    gap: 8px;
  }
  button:disabled {
    opacity: 0.5;
  }
</style>
