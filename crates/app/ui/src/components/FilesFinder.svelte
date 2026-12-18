<script lang="ts">
  import { latest } from '../lib/poll';
  // The largest files below the open folder, filtered by name, type and age.
  import { spaceApi, type Found } from '../lib/api';
  import { space } from '../lib/space.svelte';
  import { human, thousands } from '../lib/format';
  import { date } from '../lib/dates';
  import { t, tf } from '../lib/i18n';
  import Icon from './Icon.svelte';

  let text = $state('');
  let cat = $state<number | null>(null);
  let age = $state<number | null>(null);
  let found = $state<Found | null>(null);
  let checked = $state<string[]>([]);
  const ages: [number | null, string][] = [
    [null, 'Any age'],
    [30, 'Older than a month'],
    [180, 'Older than 6 months'],
    [365, 'Older than a year'],
  ];

  const findLatest = latest();
  $effect(() => {
    const key = [text, cat, age, space.path.join('/'), space.status?.generation];
    const timer = setTimeout(() => {
      void key;
      findLatest(spaceApi.find(space.path, text, cat, age), (r) => {
        found = r;
        checked = [];
      });
    }, 150);
    return () => clearTimeout(timer);
  });

  const key = (p: number[]) => p.join('/');
  function toggle(p: number[]) {
    const k = key(p);
    checked = checked.includes(k) ? checked.filter((x) => x !== k) : [...checked, k];
  }
</script>

<div class="bar">
  <input placeholder={t('Part of a file name')} bind:value={text} />
  <select bind:value={cat}>
    <option value={null}>{t('All types')}</option>
    {#each space.folder?.cat_names ?? [] as n, i}<option value={i}>{n}</option>{/each}
  </select>
  <select bind:value={age}>
    {#each ages as [v, l]}<option value={v}>{t(l)}</option>{/each}
  </select>
  {#if checked.length}
    <button class="danger" onclick={() => space.askTrash(checked.map((k) => k.split('/').map(Number)))}>
      <Icon name="TRASH" /> {tf('Move {} to trash…', checked.length)}
    </button>
  {/if}
</div>

{#if found}
  <p class="weak small">{tf('{} files · {}', thousands(found.count), human(found.bytes))}{found.count > found.hits.length ? ` · ${tf('largest {} shown', found.hits.length)}` : ''}</p>
  <table>
    <tbody>
      {#each found.hits as h (key(h.path))}
        <tr class:sel={checked.includes(key(h.path))} onclick={() => toggle(h.path)}>
          <td class="ck"><input type="checkbox" checked={checked.includes(key(h.path))} onclick={(e) => e.stopPropagation()} onchange={() => toggle(h.path)} /></td>
          <td class="name"><Icon name="FILE" color="var(--cat-{h.cat})" /> <span title={h.full}>{h.name}</span></td>
          <td class="path weak small" title={h.full}>{h.full}</td>
          <td class="num">{human(h.size)}</td>
          <td class="weak">{date(h.modified)}</td>
          <td><button class="plain" title={t('Show in file manager')} onclick={(e) => { e.stopPropagation(); space.reveal(h.path); }}><Icon name="ARROW_SQUARE_OUT" /></button></td>
        </tr>
      {/each}
    </tbody>
  </table>
{/if}

<style>
  .bar {
    display: flex;
    gap: 8px;
    margin-bottom: 8px;
    flex-wrap: wrap;
  }
  input:not([type]),
  select {
    font: inherit;
    color: var(--text);
    background: var(--card);
    border: 1px solid var(--border);
    border-radius: 10px;
    padding: 6px 10px;
  }
  input:not([type]) {
    flex: 1;
    min-width: 200px;
  }
  .danger {
    color: var(--red);
  }
  table {
    width: 100%;
    border-collapse: collapse;
    font-size: 13.5px;
    table-layout: fixed;
  }
  td {
    padding: 5px 8px;
    border-top: 1px solid color-mix(in srgb, var(--border) 50%, transparent);
    white-space: nowrap;
    overflow: hidden;
    text-overflow: ellipsis;
  }
  tr {
    cursor: pointer;
  }
  tr:hover {
    background: var(--track);
  }
  tr.sel {
    background: var(--accent-soft);
  }
  .ck {
    width: 34px;
  }
  .name {
    width: 30%;
  }
  .num {
    width: 80px;
    text-align: right;
  }
  td:nth-child(5) {
    width: 100px;
  }
  td:last-child {
    width: 40px;
  }
</style>
