// Squarified treemap layout (Bruls, Huizing & van Wijk), as in the egui
// app. `values` must be sorted largest first and positive.
export interface Rect {
  x: number;
  y: number;
  w: number;
  h: number;
}

export function squarify(values: number[], rect: Rect): Rect[] {
  const out: Rect[] = values.map(() => ({ x: 0, y: 0, w: 0, h: 0 }));
  const total = values.reduce((a, b) => a + b, 0);
  if (!values.length || total <= 0 || rect.w <= 0 || rect.h <= 0) return out;
  const scale = (rect.w * rect.h) / total;
  const areas = values.map((v) => v * scale);
  let { x, y, w, h } = rect;
  const worst = (sum: number, min: number, max: number, side: number) => {
    const s2 = sum * sum;
    const side2 = side * side;
    return Math.max((side2 * max) / s2, s2 / (side2 * min));
  };
  let i = 0;
  while (i < areas.length) {
    const side = Math.max(Math.min(w, h), 1e-9);
    let j = i + 1;
    let sum = areas[i], min = areas[i], max = areas[i];
    while (j < areas.length) {
      const a = areas[j];
      const ns = sum + a, nmin = Math.min(min, a), nmax = Math.max(max, a);
      if (worst(ns, nmin, nmax, side) > worst(sum, min, max, side)) break;
      sum = ns;
      min = nmin;
      max = nmax;
      j++;
    }
    if (w >= h) {
      const strip = sum / Math.max(h, 1e-9);
      let yy = y;
      for (let k = i; k < j; k++) {
        const hh = areas[k] / strip;
        out[k] = { x, y: yy, w: strip, h: hh };
        yy += hh;
      }
      x += strip;
      w -= strip;
    } else {
      const strip = sum / Math.max(w, 1e-9);
      let xx = x;
      for (let k = i; k < j; k++) {
        const ww = areas[k] / strip;
        out[k] = { x: xx, y, w: ww, h: strip };
        xx += ww;
      }
      y += strip;
      h -= strip;
    }
    i = j;
  }
  return out;
}
