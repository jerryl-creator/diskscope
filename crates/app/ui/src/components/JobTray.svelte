<script lang="ts">
  // Every running background job, along the bottom of the window.
  import { app } from '../lib/state.svelte';
  import { t } from '../lib/i18n';
  import Icon from './Icon.svelte';
  import type { Job } from '../lib/api';

  function open(j: Job) {
    const tab = j.page as typeof app.tab;
    if (app.place === 'drive') app.tab = tab;
  }
</script>

{#if app.jobs.length}
  <footer>
    <span class="weak small"><strong>{t('Running')}</strong></span>
    <div class="jobs">
      {#each app.jobs as j (j.id)}
        <button class="job" title={j.label} onclick={() => open(j)}>
          <div class="top">
            <Icon name={j.icon} size={15} color="var(--accent)" />
            <span class="label">{j.label}</span>
            {#if j.frac != null}<span class="weak small">{Math.round(j.frac * 100)}%</span>{/if}
          </div>
          <div class="track">
            {#if j.frac != null}
              <div class="fill" style:width="{Math.max(j.frac * 100, 2)}%"></div>
            {:else}
              <div class="fill sliding"></div>
            {/if}
          </div>
        </button>
      {/each}
    </div>
  </footer>
{/if}

<style>
  footer {
    display: flex;
    align-items: center;
    gap: 12px;
    padding: 8px 16px;
    background: var(--sidebar);
    border-top: 1px solid color-mix(in srgb, var(--border) 60%, transparent);
    animation: rise 0.25s var(--ease);
  }
  @keyframes rise {
    from {
      transform: translateY(100%);
    }
  }
  .jobs {
    display: flex;
    gap: 10px;
    overflow-x: auto;
  }
  .job {
    width: 280px;
    flex: none;
    flex-direction: column;
    align-items: stretch;
    gap: 6px;
    padding: 7px 10px;
  }
  .top {
    display: flex;
    align-items: center;
    gap: 8px;
  }
  .label {
    flex: 1;
    font-size: 12.5px;
    white-space: nowrap;
    overflow: hidden;
    text-overflow: ellipsis;
    text-align: left;
  }
  .track {
    height: 4px;
    border-radius: 2px;
    background: var(--track);
    overflow: hidden;
  }
  .fill {
    height: 100%;
    background: var(--accent);
    border-radius: 2px;
    transition: width 0.4s var(--ease);
  }
  .sliding {
    width: 30%;
    animation: slide 1.4s ease-in-out infinite;
  }
  @keyframes slide {
    from {
      transform: translateX(-100%);
    }
    to {
      transform: translateX(340%);
    }
  }
</style>
