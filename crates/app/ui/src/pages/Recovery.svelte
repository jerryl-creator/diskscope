<script lang="ts">
  // Recovery: careful, read-only tools for getting data back. Restoring
  // partitions goes through the Partitions page's dry run.
  import type { Drive } from '../lib/api';
  import { app } from '../lib/state.svelte';
  import { t } from '../lib/i18n';
  import Segmented from '../components/Segmented.svelte';
  import Assistant from './recovery/Assistant.svelte';
  import Image from './recovery/Image.svelte';
  import Lost from './recovery/Lost.svelte';
  import Report from './recovery/Report.svelte';
  import Files from './recovery/Files.svelte';
  import Clone from './recovery/Clone.svelte';

  let { drive }: { drive: Drive | undefined } = $props();
  type Sub = 'assistant' | 'image' | 'lost' | 'files' | 'clone' | 'report';
  const SUBS = ['assistant', 'image', 'lost', 'files', 'clone', 'report'] as const;
  const demo = app.info?.demo ?? '';
  let sub = $state<Sub>(demo.startsWith('rec') ? 'files' : (SUBS as readonly string[]).includes(demo) ? (demo as Sub) : app.takeSub(SUBS, 'assistant'));
  // An image handed from one tool to the next (Image disk → Lost / Files).
  let handImage = $state('');

  function openTool(tool: string) {
    const to: Record<string, string> = {
      health: 'health/smart',
      drive_info: 'health/info',
      storage_map: 'health/map',
      surface: 'tests/surface',
      overview: 'overview',
    };
    if (to[tool]) app.go(to[tool]);
    else sub = (tool === 'recover' ? 'files' : tool) as Sub;
  }

  function review(disk: string | null) {
    const i = disk ? app.drives.findIndex((d) => d.name === disk) : -1;
    if (i >= 0) app.sel = i;
    app.go('partitions');
  }
</script>

<p class="weak intro">{t('Careful, read-only tools for getting data back. Nothing here writes to the disk you are rescuing.')}</p>
<div class="top">
  <Segmented
    bind:value={sub}
    items={[
      ['assistant', 'COMPASS', 'Assistant'],
      ['image', 'COPY', 'Image disk'],
      ['lost', 'MAGNIFYING_GLASS', 'Lost partitions'],
      ['files', 'ARROW_U_UP_LEFT', 'Recover files'],
      ['clone', 'COPY', 'Clone'],
      ['report', 'CLIPBOARD_TEXT', 'Report'],
    ]}
  />
</div>

{#if sub === 'assistant'}
  <Assistant {drive} open={openTool} />
{:else if sub === 'image'}
  <Image {drive} openLost={(img) => ((handImage = img), (sub = 'lost'))} openFiles={(img) => ((handImage = img), (sub = 'files'))} />
{:else if sub === 'lost'}
  <Lost {drive} image={handImage} {review} />
{:else if sub === 'files'}
  <Files {drive} image={handImage} />
{:else if sub === 'report'}
  <Report />
{:else if sub === 'clone'}
  <Clone />
{/if}

<style>
  .intro {
    margin: 0 0 12px;
  }
  .top {
    margin-bottom: 14px;
  }
</style>
