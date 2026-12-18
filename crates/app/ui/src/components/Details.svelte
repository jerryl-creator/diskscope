<script lang="ts">
  // What is selected (or the open folder): size, files, dates, actions,
  // and what kinds of files it holds.
  import type { Folder } from '../lib/api';
  import { space } from '../lib/space.svelte';
  import { human, thousands } from '../lib/format';
  import { date } from '../lib/dates';
  import { t, tf } from '../lib/i18n';
  import Icon from './Icon.svelte';

  let { folder }: { folder: Folder } = $props();
  const one = $derived(space.selected.length === 1 ? folder.children.find((c) => c.idx === space.selected[0]) : undefined);
  const many = $derived(space.selected.length > 1 ? folder.children.filter((c) => c.idx != null && space.selected.includes(c.idx)) : []);
  const cats = $derived(
    folder.cats.map((b, i) => ({ i, b, name: folder.cat_names[i] })).filter((c) => c.b > 0).sort((a, b) => b.b - a.b),
  );
</script>

<aside class="card">
  {#if one}
    <Icon name={one.is_dir ? 'FOLDER' : 'FILE'} size={26} color="var(--cat-{one.cat})" />
    <h3 title={one.name}>{one.name}</h3>
    <div class="big">{human(one.size)}</div>
    {#if one.is_dir}<div class="weak small">{tf('{} files', thousands(one.files))}</div>{/if}
    {#if one.modified}<div class="weak small">{tf('changed {}', date(one.modified))}</div>{/if}
    <div class="acts">
      {#if one.is_dir}<button onclick={() => space.open(one.idx!)}><Icon name="FOLDER_OPEN" /> {t('Open')}</button>{/if}
      <button onclick={() => space.reveal([...space.path, one.idx!])}><Icon name="ARROW_SQUARE_OUT" /> {t('Show in file manager')}</button>
      <button class="danger" onclick={() => space.askTrash([[...space.path, one.idx!]])}><Icon name="TRASH" /> {t('Move to trash…')}</button>
    </div>
  {:else if many.length}
    <Icon name="CHECK_SQUARE" size={26} color="var(--accent)" />
    <h3>{tf('{} selected', many.length)}</h3>
    <div class="big">{human(many.reduce((a, c) => a + c.size, 0))}</div>
    <div class="acts">
      <button class="danger" onclick={() => space.askTrash(many.map((c) => [...space.path, c.idx!]))}><Icon name="TRASH" /> {tf('Move {} items to trash…', many.length)}</button>
    </div>
  {:else}
    <Icon name="FOLDER_SIMPLE" size={26} color="var(--weak)" />
    <h3 title={folder.full}>{folder.crumbs[folder.crumbs.length - 1]}</h3>
    <div class="big">{human(folder.size)}</div>
    <div class="weak small">{tf('{} files', thousands(folder.files))}</div>
    {#if folder.modified}<div class="weak small">{tf('changed {}', date(folder.modified))}</div>{/if}
    <h4>{t("What's inside")}</h4>
    {#each cats as c}
      <div class="cat">
        <div class="line"><span>{c.name}</span><span class="weak">{human(c.b)}</span></div>
        <div class="meter"><div style:width="{(c.b / Math.max(folder.size, 1)) * 100}%" style:background="var(--cat-{c.i})"></div></div>
      </div>
    {/each}
  {/if}
</aside>

<style>
  aside {
    width: 290px;
    flex: none;
    display: flex;
    flex-direction: column;
    gap: 3px;
    overflow: auto;
    padding: 18px;
  }
  h3 {
    margin: 10px 0 0;
    font-size: var(--fs-lg);
    font-weight: 650;
    word-break: break-all;
  }
  .big {
    font-size: var(--fs-2xl);
    font-weight: 650;
    margin: 2px 0 4px;
  }
  h4 {
    margin: 18px 0 8px;
    font-size: var(--fs-xs);
    font-weight: 600;
    letter-spacing: 0.04em;
    text-transform: uppercase;
    color: var(--weak);
  }
  .acts {
    display: flex;
    flex-direction: column;
    gap: 6px;
    margin-top: 14px;
  }
  .acts button {
    justify-content: flex-start;
  }
  .danger {
    color: var(--red);
  }
  .danger:hover {
    background: color-mix(in srgb, var(--red) 12%, transparent);
    border-color: color-mix(in srgb, var(--red) 40%, transparent);
  }
  .cat {
    margin-bottom: 8px;
  }
  .line {
    display: flex;
    justify-content: space-between;
    font-size: 13px;
  }
  .meter {
    height: 5px;
    background: var(--track);
    border-radius: 3px;
    overflow: hidden;
    margin-top: 3px;
  }
  .meter div {
    height: 100%;
    border-radius: 3px;
  }
</style>
