// The same translations as the other apps: crates/core/src/i18n/*.txt,
// keyed by the English text.
let table: Record<string, string> = {};

export function setTable(t: Record<string, string>) {
  table = t;
}

/** `english` in the current language. */
export function t(english: string): string {
  return table[english] ?? english;
}

const SLOT = /\{(\w*)(?::[^}]*)?\}/g;

/**
 * Translates a template, then fills its slots with `args` in the order
 * they appear in the English text. A slot is `{}`, `{0}` or named like
 * Rust's `{count}` (so the keys match the Rust apps'); a translation may
 * move named and numbered slots around.
 */
export function tf(template: string, ...args: (string | number)[]): string {
  const named: Record<string, string> = {};
  const plain: string[] = [];
  let k = 0;
  for (const m of template.matchAll(SLOT)) {
    const n = m[1];
    if (n === '') plain.push(String(args[k++] ?? ''));
    else if (/^\d+$/.test(n)) continue;
    else if (!(n in named)) named[n] = String(args[k++] ?? '');
  }
  let i = 0;
  return t(template).replace(SLOT, (_, n: string) =>
    n === '' ? (plain[i++] ?? '') : /^\d+$/.test(n) ? String(args[Number(n)] ?? '') : (named[n] ?? ''),
  );
}
