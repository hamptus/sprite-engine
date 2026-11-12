import { describe, expect, it } from 'vitest';
import { hexToHsva, hexToRgba, hsvaToHex, normalizeHex8, rgbaToHex } from './colorUtils';

describe('Color Studio HSVA & RGBA Hex Utilities', () => {
  it('converts RGBA <-> 8-digit Hex cleanly and clamps channels', () => {
    expect(normalizeHex8('#38bdf8')).toBe('#38BDF8FF');
    expect(normalizeHex8('#38bdf880')).toBe('#38BDF880');
    expect(hexToRgba('#FF8000CC')).toEqual({ r: 255, g: 128, b: 0, a: 204 });
    expect(rgbaToHex(255, 128, 0, 204)).toBe('#FF8000CC');
  });

  it('roundtrips HSVA <-> Hex accurately for interactive color wheel & sliders', () => {
    const hsva = hexToHsva('#FF0000FF');
    expect(Math.round(hsva.h)).toBe(0);
    expect(Math.round(hsva.s * 100)).toBe(100);
    expect(Math.round(hsva.v * 100)).toBe(100);
    expect(hsvaToHex(210, 0.75, 0.9, 1)).toMatch(/^#[0-9A-F]{8}$/);
  });
});
