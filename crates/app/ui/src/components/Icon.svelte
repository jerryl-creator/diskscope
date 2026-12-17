<script lang="ts">
  import { icons, type Icon } from '../lib/icons';

  let { name, size = 16, color }: { name: Icon | string; size?: number; color?: string } = $props();
  const glyph = $derived(icons[name as Icon] ?? '');
</script>

<i class="ph" aria-hidden="true" style:font-size="{size}px" style:color>{glyph}</i>
