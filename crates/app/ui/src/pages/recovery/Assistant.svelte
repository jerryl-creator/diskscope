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
  <div class="section-head head">
    <div>
      <h2>{t('What happened?')}</h2>
      <p>{t('Answer a few questions and get the safest steps for your situation.')}</p>
    </div>
  </div>
  <div class="grid">
    {#each list as s}
      <button class="sit" onclick={() => pick(s)}>
        <span class="ic" style:--c={LOOK[s.id][1]}><Icon name={LOOK[s.id][0]} size={24} color={LOOK[s.id][1]} /></span>
        <span class="txt"><strong>{s.title}</strong><span class="weak small">{s.blurb}</span></span>
        <Icon name="CARET_RIGHT" color="var(--weak)" />
      </button>
    {/each}
  </div>
{:else}
  <button class="ghost back" onclick={() => (sit = null)}><Icon name="ARROW_LEFT" size={14} /> {t('All situations')}</button>
  <div class="section-head head">
    <div>
      <h2>{sit.title}</h2>
      {#if drive && sit.id !== 3}<p>{t('Drive:')} {drive.model || drive.name} ({drive.name})</p>{/if}
    </div>
  </div>
  {#if !steps}
    <div class="empty"><span class="spin"></span></div>
  {:else}
    {@const numbered = steps.map((s, i) => steps!.slice(0, i + 1).filter((x) => !x.caution).length)}
    <ol class="steps">
      {#each steps as st, i}
        <li class="step" class:caution={st.caution}>
          <span class="num">{#if st.caution}<Icon name="WARNING" size={18} color="var(--yellow)" />{:else}{numbered[i]}{/if}</span>
          <div class="body">
            <strong>{st.title}</strong>
            <p class="weak small">{st.detail}</p>
            {#if st.tool}<button class="small" onclick={() => open(st.tool!)}>{st.tool_label} <Icon name="ARROW_RIGHT" size={12} /></button>{/if}
          </div>
        </li>
      {/each}
    </ol>
  {/if}
{/if}

<style>
  .head {
    margin-bottom: 14px;
  }
  h2 {
    font-size: var(--fs-xl);
    font-weight: 650;
  }
  .back {
    margin: -6px 0 6px -8px;
  }
  .grid {
    display: grid;
    grid-template-columns: repeat(auto-fill, minmax(360px, 1fr));
    gap: 12px;
  }
  .sit {
    background: var(--card);
    border-radius: var(--radius-lg);
    padding: 16px;
    gap: 14px;
    text-align: left;
    white-space: normal;
    align-items: center;
  }
  .sit:hover {
    background: var(--card);
    border-color: color-mix(in srgb, var(--accent) 50%, transparent);
  }
  .ic {
    width: 46px;
    height: 46px;
    border-radius: 13px;
    flex: none;
    display: grid;
    place-items: center;
    background: color-mix(in srgb, var(--c) 15%, transparent);
  }
  .txt {
    flex: 1;
    display: flex;
    flex-direction: column;
    gap: 2px;
  }
  .steps {
    list-style: none;
    margin: 0;
    padding: 0;
    display: flex;
    flex-direction: column;
    position: relative;
    max-width: 860px;
  }
  /* The line joining the step numbers. */
  .steps::before {
    content: '';
    position: absolute;
    left: 15px;
    top: 16px;
    bottom: 16px;
    width: 2px;
    background: var(--line);
  }
  .step {
    display: flex;
    gap: 16px;
    padding-bottom: 14px;
    position: relative;
  }
  .num {
    width: 32px;
    height: 32px;
    border-radius: 50%;
    flex: none;
    display: grid;
    place-items: center;
    font-weight: 700;
    color: var(--accent);
    background: var(--accent-soft);
    border: 2px solid var(--bg);
    z-index: 1;
  }
  .body {
    flex: 1;
    background: var(--card);
    border: 1px solid var(--line);
    border-radius: var(--radius);
    padding: 12px 16px;
    display: flex;
    flex-direction: column;
    gap: 6px;
    align-items: flex-start;
  }
  .caution .num {
    background: color-mix(in srgb, var(--yellow) 18%, var(--bg));
  }
  .caution .body {
    border-color: color-mix(in srgb, var(--yellow) 45%, transparent);
    background: color-mix(in srgb, var(--yellow) 7%, var(--card));
  }
  .caution strong {
    color: var(--yellow);
  }
</style>
