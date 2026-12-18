<script lang="ts">
  // Recovery: careful, read-only tools for getting data back. Restoring
  // partitions goes through the Partitions page's dry run.
  import type { Drive } from '../lib/api';
  import { app } from '../lib/state.svelte';
  import { t } from '../lib/i18n';
  import Icon from '../components/Icon.svelte';
  import Assistant from './recovery/Assistant.svelte';
  import Image from './recovery/Image.svelte';
  import Lost from './recovery/Lost.svelte';
  import Report from './recovery/Report.svelte';
  import Files from './recovery/Files.svelte';
  import Clone from './recovery/Clone.svelte';

  let { drive }: { drive: Drive | undefined } = $props();
  // Which tool shows is picked in the page bar.
  const sub = $derived(app.subOf('recover'));
  const setSub = (s: string) => (app.subs.recover = s);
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
    else setSub(tool === 'recover' ? 'files' : tool);
  }

  function review(disk: string | null) {
    const i = disk ? app.drives.findIndex((d) => d.name === disk) : -1;
    if (i >= 0) app.sel = i;
    app.go('partitions');
  }
</script>

{#if sub !== 'files' && sub !== 'clone'}
  <p class="note small"><Icon name="SHIELD_CHECK" size={14} color="var(--green)" /> {t('Careful, read-only tools for getting data back. Nothing here writes to the disk you are rescuing.')}</p>
{/if}

{#if sub === 'assistant'}
  <Assistant {drive} open={openTool} />
{:else if sub === 'image'}
  <Image {drive} openLost={(img) => ((handImage = img), setSub('lost'))} openFiles={(img) => ((handImage = img), setSub('files'))} />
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
  .note {
    display: flex;
    align-items: center;
    gap: 8px;
    color: var(--weak);
    margin-bottom: 16px;
  }
</style>
