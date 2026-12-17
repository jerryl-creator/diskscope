<script lang="ts">
  import { recApi, type Drive, type SituationView, type StepView } from '../../lib/api';
  import { app } from '../../lib/state.svelte';
  import { t } from '../../lib/i18n';
  import { GREEN, RED, YELLOW } from '../../lib/format';
  import Icon from '../../components/Icon.svelte';

  let { drive, open }: { drive: Drive | undefined; open: (tool: string) => void } = $props();
  let list = $state<SituationView[]>([]);
  let sit = $state<SituationView | null>(null);
  let steps = $state<StepView[] | null>(null);
  recApi.situations().then((s) => (list = s));

  const LOOK: [string, string][] = [
    ['TRASH', '#4f9cf9'],
    ['SQUARES_FOUR', '#a77bf3'],
    ['HEARTBEAT', RED],
    ['USB', YELLOW],
    ['SHIELD_CHECK', GREEN],
  ];

  async function pick(s: SituationView) {
    sit = s;
    steps = null;
    steps = await recApi.steps(s.id, drive?.name ?? null);
  }
</script>

{#if !sit}
  <h2>{t('What happened?')}</h2>
  <div class="grid">
    {#each list as s}
      <button class="card sit" onclick={() => pick(s)}>
        <span class="ic" style:--c={LOOK[s.id][1]}><Icon name={LOOK[s.id][0]} size={24} color={LOOK[s.id][1]} /></span>
        <span class="txt"><strong>{s.title}</strong><span class="weak">{s.blurb}</span></span>
        <Icon name="CARET_RIGHT" color="var(--weak)" />
      </button>
    {/each}
  </div>
{:else}
  <div class="row">
    <button onclick={() => (sit = null)}>{t('← All situations')}</button>
    <h2>{sit.title}</h2>
  </div>
  {#if drive && sit.id !== 3}<p class="weak">{t('Drive:')} {drive.model || drive.name} ({drive.name})</p>{/if}
  {#if !steps}
    <p class="weak">…</p>
  {:else}
    {@const numbered = steps.map((s, i) => steps!.slice(0, i + 1).filter((x) => !x.caution).length)}
    {#each steps as st, i}
      <div class="card step" class:caution={st.caution}>
        <span class="num">{#if st.caution}<Icon name="WARNING" size={20} color={YELLOW} />{:else}{numbered[i]}{/if}</span>
        <div>
          <strong style:color={st.caution ? YELLOW : undefined}>{st.title}</strong>
          <p class="weak">{st.detail}</p>
          {#if st.tool}<button onclick={() => open(st.tool!)}><Icon name="CARET_RIGHT" /> {st.tool_label}</button>{/if}
        </div>
      </div>
    {/each}
  {/if}
{/if}

<style>
  h2 {
    font-size: 18px;
    margin: 0 0 12px;
  }
  .row {
    display: flex;
    gap: 12px;
    align-items: center;
    margin-bottom: 8px;
  }
  .row h2 {
    margin: 0;
  }
  .grid {
    display: grid;
    grid-template-columns: repeat(auto-fill, minmax(380px, 1fr));
    gap: 14px;
  }
  .sit {
    display: flex;
    gap: 14px;
    align-items: center;
    text-align: left;
    font: inherit;
    color: inherit;
    cursor: pointer;
  }
  .sit:hover {
    border-color: var(--accent);
  }
  .ic {
    width: 44px;
    height: 44px;
    border-radius: 12px;
    flex: none;
    display: flex;
    align-items: center;
    justify-content: center;
    background: color-mix(in srgb, var(--c) 16%, transparent);
  }
  .txt {
    flex: 1;
    display: flex;
    flex-direction: column;
    gap: 2px;
  }
  .step {
    display: flex;
    gap: 14px;
    margin-bottom: 10px;
  }
  .step.caution {
    border-color: color-mix(in srgb, #e8a317 50%, transparent);
    background: color-mix(in srgb, #e8a317 8%, var(--card));
  }
  .step p {
    margin: 4px 0 8px;
  }
  .num {
    font-size: 20px;
    font-weight: 700;
    color: var(--accent);
    width: 24px;
    flex: none;
  }
</style>
