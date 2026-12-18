<script lang="ts">
  // The window: the top bar, then the page bar (drive and sub-menu), the
  // page, and the job tray at the bottom.
  import { onMount } from 'svelte';
  import { app } from './lib/state.svelte';
  import TopBar from './components/TopBar.svelte';
  import PageBar from './components/PageBar.svelte';
  import JobTray from './components/JobTray.svelte';
  import Menu from './components/Menu.svelte';
  import DriveOverview from './pages/DriveOverview.svelte';
  import AllDrives from './pages/AllDrives.svelte';
  import Space from './pages/Space.svelte';
  import Health from './pages/Health.svelte';
  import Tests from './pages/Tests.svelte';
  import Partitions from './pages/Partitions.svelte';
  import Recovery from './pages/Recovery.svelte';

  onMount(() => {
    app.start();
  });

  // Pages that fill the window (maps, lists) rather than read as a column.
  const wide = $derived(app.place === 'folders' || (app.place === 'drive' && (app.tab === 'space' || (app.tab === 'recover' && app.subOf('recover') === 'files'))));
</script>

{#key app.langGen}
  <div class="shell">
    <TopBar />
    {#if app.place === 'drive' && app.drive}
      <PageBar drive={app.drive} tab={app.tab} />
    {/if}
    <main class="scroll">
      <div class="content" class:wide>
        {#if app.place === 'drive' && app.drive}
          {#key `${app.drive.name}/${app.tab}/${app.navGen}`}
            <div class="page">
              {#if app.tab === 'overview'}
                <DriveOverview drive={app.drive} index={app.sel} />
              {:else if app.tab === 'space'}
                <Space drive={app.drive} />
              {:else if app.tab === 'health'}
                <Health drive={app.drive} />
              {:else if app.tab === 'tests'}
                <Tests drive={app.drive} />
              {:else if app.tab === 'partitions'}
                <Partitions drive={app.drive} />
              {:else if app.tab === 'recover'}
                <Recovery drive={app.drive} />
              {/if}
            </div>
          {/key}
        {:else if app.place === 'folders'}
          <div class="page"><Space /></div>
        {:else}
          <div class="page"><AllDrives /></div>
        {/if}
      </div>
    </main>
    <JobTray />
  </div>
  <Menu />
{/key}

<style>
  .shell {
    display: flex;
    flex-direction: column;
    height: 100%;
  }
  main {
    flex: 1;
    min-height: 0;
    display: flex;
    flex-direction: column;
  }
  .content {
    flex: 1;
    display: flex;
    flex-direction: column;
    width: 100%;
    max-width: 1240px;
    margin: 0 auto;
    padding: 22px 28px 32px;
  }
  .content.wide {
    max-width: none;
  }
  .page {
    flex: 1;
    display: flex;
    flex-direction: column;
    animation: fade 0.2s var(--ease);
  }
  @keyframes fade {
    from {
      opacity: 0;
      transform: translateY(3px);
    }
  }
</style>
