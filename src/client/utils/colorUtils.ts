export interface RgbaChannels {
  r: number;
  g: number;
  b: number;
  a: number;
}

export interface HsvaColor {
  h: number; // 0..360
  s: number; // 0..1
  v: number; // 0..1
  a: number; // 0..1
}

function clampByte(n: number): number {
  if (!Number.isFinite(n)) return 0;
  return Math.max(0, Math.min(255, Math.round(n)));
}

function toHex2(n: number): string {
  return clampByte(n).toString(16).padStart(2, '0').toUpperCase();
}

export function normalizeHex8(raw: string, fallback = '#000000FF'): string {
  const clean = raw.trim().replace(/^#/, '');
  if (/^[0-9a-fA-F]{6}$/.test(clean)) {
    return `#${clean.toUpperCase()}FF`;
  }
  if (/^[0-9a-fA-F]{8}$/.test(clean)) {
    return `#${clean.toUpperCase()}`;
  }
  if (/^[0-9a-fA-F]{3}$/.test(clean)) {
    const r = clean[0] + clean[0];
    const g = clean[1] + clean[1];
    const b = clean[2] + clean[2];
    return `#${(r + g + b).toUpperCase()}FF`;
  }
  return fallback;
}

export function hexToRgba(hex: string): RgbaChannels {
  const norm = normalizeHex8(hex);
  return {
    r: parseInt(norm.slice(1, 3), 16),
    g: parseInt(norm.slice(3, 5), 16),
    b: parseInt(norm.slice(5, 7), 16),
    a: parseInt(norm.slice(7, 9), 16),
  };
}

export function rgbaToHex(r: number, g: number, b: number, a = 255): string {
  return `#${toHex2(r)}${toHex2(g)}${toHex2(b)}${toHex2(a)}`;
}

export function hexToRgbHex6(hex: string): string {
  return normalizeHex8(hex).slice(0, 7);
}

export function hexToCssRgba(hex: string): string {
  const { r, g, b, a } = hexToRgba(hex);
  return `rgba(${r}, ${g}, ${b}, ${(a / 255).toFixed(3)})`;
}

export function hexToHsva(hex: string): HsvaColor {
  const { r: r8, g: g8, b: b8, a: a8 } = hexToRgba(hex);
  const r = r8 / 255;
  const g = g8 / 255;
  const b = b8 / 255;
  const max = Math.max(r, g, b);
  const min = Math.min(r, g, b);
  const d = max - min;

  let h = 0;
  if (d > 1e-6) {
    if (max === r) {
      h = ((g - b) / d) % 6;
    } else if (max === g) {
      h = (b - r) / d + 2;
    } else {
      h = (r - g) / d + 4;
    }
    h *= 60;
    if (h < 0) h += 360;
  }

  const s = max === 0 ? 0 : d / max;
  const v = max;
  return { h, s, v, a: a8 / 255 };
}

export function hsvaToHex(h: number, s: number, v: number, a = 1): string {
  const hue = ((h % 360) + 360) % 360;
  const sat = Math.max(0, Math.min(1, s));
  const val = Math.max(0, Math.min(1, v));
  const alpha = Math.max(0, Math.min(1, a));

  const c = val * sat;
  const x = c * (1 - Math.abs(((hue / 60) % 2) - 1));
  const m = val - c;

  let r1 = 0;
  let g1 = 0;
  let b1 = 0;

  if (hue < 60) {
    r1 = c;
    g1 = x;
  } else if (hue < 120) {
    r1 = x;
    g1 = c;
  } else if (hue < 180) {
    g1 = c;
    b1 = x;
  } else if (hue < 240) {
    g1 = x;
    b1 = c;
  } else if (hue < 300) {
    r1 = x;
    b1 = c;
  } else {
    r1 = c;
    b1 = x;
  }

  return rgbaToHex((r1 + m) * 255, (g1 + m) * 255, (b1 + m) * 255, alpha * 255);
}
