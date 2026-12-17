<script lang="ts">
  import { onMount } from 'svelte';
  import { app } from './lib/state.svelte';
  import { t } from './lib/i18n';
  import Sidebar from './components/Sidebar.svelte';
  import DriveHeader from './components/DriveHeader.svelte';
  import JobTray from './components/JobTray.svelte';
  import DriveOverview from './pages/DriveOverview.svelte';
  import AllDrives from './pages/AllDrives.svelte';
  import NotYet from './pages/NotYet.svelte';
  import Space from './pages/Space.svelte';
  import Health from './pages/Health.svelte';
  import Tests from './pages/Tests.svelte';
  import Partitions from './pages/Partitions.svelte';
  import Recovery from './pages/Recovery.svelte';
  import Menu from './components/Menu.svelte';

  onMount(() => {
    app.start();
  });

  const names: Record<string, string> = {
    space: 'Space',
    health: 'Health',
    tests: 'Tests',
    partitions: 'Partitions',
    recover: 'Recover',
    folders: 'Folders',
    recovery: 'Recovery tools',
  };
</script>

{#key app.langGen}
  <div class="shell">
    <Sidebar />
    <div class="side">
      <main class="scroll">
        {#if app.place === 'drive' && app.drive}
          <DriveHeader drive={app.drive} />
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
              {:else}
                <NotYet name={t(names[app.tab])} />
              {/if}
            </div>
          {/key}
        {:else if app.place === 'all' || app.place === 'drive'}
          <AllDrives />
        {:else if app.place === 'folders'}
          <Space />
        {:else if app.place === 'recovery'}
          {#key app.navGen}
            <h1 class="ptitle">{t('Recovery tools')}</h1>
            <Recovery drive={app.drive} />
          {/key}
        {:else}
          <NotYet name={t(names[app.place])} />
        {/if}
      </main>
      <JobTray />
    </div>
  </div>
  <Menu />
{/key}

<style>
  .ptitle {
    font-size: 22px;
    margin: 0 0 6px;
  }
  .shell {
    display: flex;
    height: 100%;
  }
  .side {
    flex: 1;
    display: flex;
    flex-direction: column;
    min-width: 0;
  }
  main {
    flex: 1;
    padding: 24px 30px;
    display: flex;
    flex-direction: column;
  }
  .page {
    flex: 1;
    display: flex;
    flex-direction: column;
  }
  .page {
    animation: fade 0.22s var(--ease);
  }
  @keyframes fade {
    from {
      opacity: 0;
      transform: translateY(4px);
    }
  }
</style>
