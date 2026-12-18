/** Unix seconds as a date (YYYY-MM-DD); "" for unknown. */
export function date(secs: number): string {
  if (!secs) return '';
  const d = new Date(secs * 1000);
  const p = (n: number) => String(n).padStart(2, '0');
  return `${d.getFullYear()}-${p(d.getMonth() + 1)}-${p(d.getDate())}`;
}
