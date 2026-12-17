// Same output as crates/core/src/units.rs and the egui helpers.
const UNITS = ['B', 'K', 'M', 'G', 'T', 'P', 'E'];

export function human(bytes: number): string {
  let v = bytes;
  let i = 0;
  while (v >= 1024 && i < UNITS.length - 1) {
    v /= 1024;
    i++;
  }
  if (i === 0) return `${bytes}B`;
  return v < 10 ? `${v.toFixed(1)}${UNITS[i]}` : `${v.toFixed(0)}${UNITS[i]}`;
}

export function thousands(n: number): string {
  return Math.round(n).toLocaleString('en-US');
}

export const GREEN = '#34c759';
export const YELLOW = '#e8a317';
export const RED = '#ef4b4b';

/** Fill colour of a usage bar: red when nearly full. */
export function fillColor(frac: number): string {
  return frac > 0.95 ? RED : frac > 0.85 ? YELLOW : 'var(--accent)';
}

/** Colour of a partition by its filesystem or type. */
export function partColor(label: string | null): string {
  const l = (label ?? '').toLowerCase();
  if (!l) return '#64748b';
  if (l.includes('efi') || l.includes('fat')) return '#f59e0b';
  if (l.includes('microsoft basic') || l.includes('ntfs') || l.includes('exfat')) return '#3b82f6';
  if (l.includes('swap')) return '#a855f7';
  if (l.includes('lvm') || l.includes('crypt') || l.includes('luks')) return '#14b8a6';
  if (l.includes('raid')) return '#ec4899';
  if (l.includes('reserved') || l.includes('recovery') || l.includes('bios boot')) return '#64748b';
  if (['linux', 'ext', 'btrfs', 'xfs', 'f2fs'].some((k) => l.includes(k))) return '#22c55e';
  return '#f97316';
}

export function statusColor(s: string | undefined): string {
  return s === 'good' ? GREEN : s === 'warning' ? YELLOW : s === 'failing' ? RED : 'var(--weak)';
}
