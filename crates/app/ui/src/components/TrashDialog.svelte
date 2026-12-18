<script lang="ts">
  // The dry run before moving anything to the trash, then the outcome.
  import { space } from '../lib/space.svelte';
  import { human, thousands } from '../lib/format';
  import { t, tf } from '../lib/i18n';
  import Dialog from './Dialog.svelte';
  import Icon from './Icon.svelte';

  const c = $derived(space.confirm!);
  const ok = $derived(c.plans.filter((p) => !p.problems.length));
  const total = $derived(ok.reduce((a, p) => a + p.size, 0));
</script>

<Dialog onclose={() => (space.confirm = null)}>
  <h2><Icon name="TRASH" size={22} color="var(--red)" /> {t('Move to trash')}</h2>
  {#if !c.result}
    <p class="weak">{t('Items go to the trash, so they can be restored from there.')}</p>
    <ul>
      {#each c.plans as p}
        <li class:bad={p.problems.length}>
          <span class="path">{p.full}</span>
          <span class="weak small">{human(p.size)} · {tf('{} file(s)', thousands(p.files))}</span>
          {#each p.problems as pr}<span class="problem small">✗ {pr}</span>{/each}
        </li>
      {/each}
    </ul>
    <div class="row">
      <button onclick={() => (space.confirm = null)}>{t('Cancel')}</button>
      <button class="primary red" disabled={!ok.length} onclick={() => space.doTrash()}>
        <Icon name="TRASH" /> {tf('Move {} to trash ({})', ok.length, human(total))}
      </button>
    </div>
  {:else}
    <ul>
      {#each c.result as line}<li class:bad={line.startsWith('✗')}>{line}</li>{/each}
    </ul>
    <div class="row"><button class="primary" onclick={() => (space.confirm = null)}>{t('Done')}</button></div>
  {/if}
</Dialog>

<style>
  h2 {
    display: flex;
    gap: 10px;
    align-items: center;
    margin: 0 0 6px;
    font-size: 19px;
  }
  ul {
    list-style: none;
    padding: 0;
    margin: 12px 0;
    display: flex;
    flex-direction: column;
    gap: 8px;
    max-height: 340px;
    overflow: auto;
  }
  li {
    display: flex;
    flex-direction: column;
    background: var(--bg);
    border-radius: 10px;
    padding: 8px 12px;
    word-break: break-all;
  }
  li.bad {
    opacity: 0.85;
  }
  .problem {
    color: var(--red);
  }
  .row {
    display: flex;
    justify-content: flex-end;
    gap: 8px;
  }
  .red {
    background: var(--red);
    border-color: var(--red);
  }
  button:disabled {
    opacity: 0.5;
    cursor: default;
  }
</style>
