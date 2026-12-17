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

/** Translates a template, then fills `{}` (in order) or `{0}`, `{1}`… */
export function tf(template: string, ...args: (string | number)[]): string {
  let i = 0;
  return t(template).replace(/\{(\d*)\}/g, (_, n: string) => String(args[n === '' ? i++ : Number(n)] ?? ''));
}
