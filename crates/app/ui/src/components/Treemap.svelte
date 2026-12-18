<script lang="ts">
  // Tiles sized by bytes and coloured by file type; big folders show their
  // own largest entries inside.
  import type { Tile } from '../lib/api';
  import { space } from '../lib/space.svelte';
  import { squarify, type Rect } from '../lib/squarify';
  import { human } from '../lib/format';
  import { t, tf } from '../lib/i18n';
  import { showMenu } from './Menu.svelte';

  let { tiles }: { tiles: Tile[] } = $props();
  let w = $state(0);
  let h = $state(0);
  const GAP = 3;
  const HEAD = 22;

  const laid = $derived.by(() => {
    const shown = tiles.filter((t) => t.size > 0);
    const rects = squarify(shown.map((t) => t.size), { x: 0, y: 0, w, h });
    return shown.map((tile, k) => {
      const r = rects[k];
      const nest = tile.is_dir && tile.children.length > 0 && r.w > 110 && r.h > 70;
      let inner: { tile: Tile; r: Rect }[] = [];
      if (nest) {
        const kids = tile.children.filter((c) => c.size > 0);
        const box = { x: 4, y: HEAD, w: r.w - GAP - 8, h: r.h - GAP - HEAD - 4 };
        const scale = kids.reduce((a, c) => a + c.size, 0) / tile.size;
        // Leave room for what isn't listed, so areas stay true to size.
        const used = { ...box, w: box.w, h: box.h * Math.min(1, scale) };
        inner = squarify(kids.map((c) => c.size), used).map((rr, j) => ({ tile: kids[j], r: rr }));
      }
      return { tile, r, inner };
    });
  });

  function menu(e: MouseEvent, tile: Tile) {
    if (tile.idx == null) return;
    const i = tile.idx;
    if (!space.selected.includes(i)) space.select(i, false);
    const items = [];
    if (tile.is_dir) items.push({ icon: 'FOLDER_OPEN', label: t('Open'), run: () => space.open(i) });
    items.push({ icon: 'ARROW_SQUARE_OUT', label: t('Show in file manager'), run: () => space.reveal([...space.path, i]) });
    const sel = space.selected.length > 1 ? space.selected : [i];
    items.push({
      icon: 'TRASH',
      label: sel.length > 1 ? tf('Move {} items to trash…', sel.length) : t('Move to trash…'),
      danger: true,
      run: () => space.askTrash(sel.map((s) => [...space.path, s])),
    });
    showMenu(e, items);
  }
</script>

<div class="map" bind:clientWidth={w} bind:clientHeight={h}>
  {#each laid as { tile, r, inner } (tile.idx ?? -1)}
    {@const sel = tile.idx != null && space.selected.includes(tile.idx)}
    <div
      class="cell"
      class:sel
      class:rest={tile.idx == null}
      role="button"
      tabindex="-1"
      style:left="{r.x}px"
      style:top="{r.y}px"
      style:width="{Math.max(r.w - GAP, 0)}px"
      style:height="{Math.max(r.h - GAP, 0)}px"
      style:--c="var(--cat-{tile.cat})"
      title="{tile.name}\n{human(tile.size)}{tile.is_dir ? ` · ${tf('{} files', tile.files)}` : ''}"
      onclick={(e) => tile.idx != null && space.select(tile.idx, e.ctrlKey || e.metaKey)}
      ondblclick={() => tile.idx != null && tile.is_dir && space.open(tile.idx)}
      oncontextmenu={(e) => menu(e, tile)}
      onkeydown={() => {}}
    >
      {#if r.w > 44 && r.h > 20}
        <div class="cap" class:inline={inner.length > 0}>
          <span class="name">{tile.name}</span>
          {#if r.h > 40 || inner.length}<span class="size">{human(tile.size)}</span>{/if}
        </div>
      {/if}
      {#each inner as { tile: c, r: cr }}
        <div class="kid" style:left="{cr.x}px" style:top="{cr.y}px" style:width="{Math.max(cr.w - 2, 0)}px" style:height="{Math.max(cr.h - 2, 0)}px" style:--c="var(--cat-{c.cat})">
          {#if cr.w > 60 && cr.h > 30}<span>{c.name}</span>{/if}
        </div>
      {/each}
    </div>
  {/each}
</div>

<style>
  .map {
    position: relative;
    width: 100%;
    height: 100%;
    min-height: 260px;
  }
  .cell {
    position: absolute;
    border-radius: 8px;
    background: color-mix(in srgb, var(--c) 62%, var(--card));
    color: #0d0d12;
    overflow: hidden;
    cursor: pointer;
    transition: filter 0.12s, outline-color 0.12s, left 0.35s var(--ease), top 0.35s var(--ease), width 0.35s var(--ease), height 0.35s var(--ease);
    outline: 2px solid transparent;
    outline-offset: -2px;
  }
  .cell:hover {
    filter: brightness(1.1);
  }
  .cell.sel {
    outline-color: var(--text);
  }
  .cell.rest {
    background: color-mix(in srgb, var(--weak) 30%, var(--card));
    color: var(--text);
    cursor: default;
  }
  .cap {
    position: relative;
    z-index: 1;
    display: flex;
    flex-direction: column;
    padding: 4px 7px;
    pointer-events: none;
    line-height: 1.2;
  }
  .cap.inline {
    flex-direction: row;
    gap: 8px;
    align-items: baseline;
    padding: 3px 7px;
  }
  .cap.inline .size {
    flex: none;
  }
  .name {
    font-size: 12.5px;
    font-weight: 600;
    white-space: nowrap;
    overflow: hidden;
    text-overflow: ellipsis;
  }
  .size {
    font-size: 11.5px;
    opacity: 0.8;
  }
  .kid {
    position: absolute;
    border-radius: 5px;
    background: color-mix(in srgb, var(--c) 82%, white);
    opacity: 0.85;
    pointer-events: none;
    overflow: hidden;
  }
  .kid span {
    font-size: 11px;
    padding: 2px 5px;
    display: block;
    white-space: nowrap;
    overflow: hidden;
    text-overflow: ellipsis;
  }
</style>
