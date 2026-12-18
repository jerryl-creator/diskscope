<script lang="ts">
  import type { Folder } from '../lib/api';
  import { space } from '../lib/space.svelte';
  import { human, thousands } from '../lib/format';
  import { date } from '../lib/dates';
  import { t, tf } from '../lib/i18n';
  import Icon from './Icon.svelte';
  import { showMenu } from './Menu.svelte';

  let { folder }: { folder: Folder } = $props();
  const max = $derived(Math.max(1, ...folder.children.map((c) => c.size)));

  function menu(e: MouseEvent, i: number, dir: boolean) {
    if (!space.selected.includes(i)) space.select(i, false);
    const sel = space.selected.length > 1 ? space.selected : [i];
    showMenu(e, [
      ...(dir ? [{ icon: 'FOLDER_OPEN', label: t('Open'), run: () => space.open(i) }] : []),
      { icon: 'ARROW_SQUARE_OUT', label: t('Show in file manager'), run: () => space.reveal([...space.path, i]) },
      {
        icon: 'TRASH',
        label: sel.length > 1 ? tf('Move {} items to trash…', sel.length) : t('Move to trash…'),
        danger: true,
        run: () => space.askTrash(sel.map((s) => [...space.path, s])),
      },
    ]);
  }
</script>

<table>
  <thead>
    <tr><th>{t('Name')}</th><th class="num">{t('Size')}</th><th></th><th class="num">{t('Files')}</th><th>{t('Modified')}</th></tr>
  </thead>
  <tbody>
    {#each folder.children as c (c.idx ?? -1)}
      {@const i = c.idx}
      <tr
        class:sel={i != null && space.selected.includes(i)}
        onclick={(e) => i != null && space.select(i, e.ctrlKey || e.metaKey)}
        ondblclick={() => i != null && c.is_dir && space.open(i)}
        oncontextmenu={(e) => i != null && menu(e, i, c.is_dir)}
      >
        <td class="name">
          <Icon name={c.is_dir ? 'FOLDER' : 'FILE'} color="var(--cat-{c.cat})" />
          <span>{c.name}</span>
        </td>
        <td class="num">{human(c.size)}</td>
        <td class="bar"><div style:width="{(c.size / max) * 100}%" style:background="var(--cat-{c.cat})"></div></td>
        <td class="num weak">{c.is_dir ? thousands(c.files) : ''}</td>
        <td class="weak">{date(c.modified)}</td>
      </tr>
    {/each}
  </tbody>
</table>

<style>
  table {
    width: 100%;
    border-collapse: collapse;
    font-size: 13.5px;
  }
  th {
    text-align: left;
    font-weight: 600;
    color: var(--weak);
    font-size: 12px;
    padding: 6px 10px;
    position: sticky;
    top: 0;
    background: var(--card);
  }
  td {
    padding: 6px 10px;
    border-top: 1px solid color-mix(in srgb, var(--border) 50%, transparent);
  }
  tr {
    cursor: pointer;
  }
  tbody tr:hover {
    background: var(--track);
  }
  tr.sel {
    background: var(--accent-soft);
  }
  .name {
    display: flex;
    align-items: center;
    gap: 8px;
    max-width: 420px;
  }
  .name span {
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }
  .num {
    text-align: right;
    white-space: nowrap;
  }
  .bar {
    width: 26%;
  }
  .bar div {
    height: 6px;
    border-radius: 3px;
    min-width: 2px;
  }
</style>
