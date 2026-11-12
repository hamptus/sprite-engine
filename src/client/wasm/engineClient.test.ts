import { readFileSync } from 'node:fs';
import { resolve } from 'node:path';
import { describe, expect, it } from 'vitest';
import {
  createDefaultToolSettings,
  ensureWasmInitialized,
  getColorHarmonies,
  getShadingRamp,
  SpriteTabSession,
} from './engineClient';

describe('SpriteTabSession & WASM Engine Client', () => {
  it('initializes WASM, renders starter sprite, draws strokes, undoes, and exports .aseprite', async () => {
    const wasmBytes = readFileSync(
      resolve(process.cwd(), 'src/client/wasm/pkg/sprite_wasm_bg.wasm')
    );
    await ensureWasmInitialized(wasmBytes);

    const session = SpriteTabSession.createStarter('doc-hero', 'Hero Idle');
    expect(session.state.width).toBe(32);
    expect(session.state.height).toBe(32);
    expect(session.state.frames.length).toBe(2);

    const settings = createDefaultToolSettings();
    settings.tool = 'pencil';
    settings.primary = '#FF3366FF';

    session.pointerDown(4, 4, settings, false);
    session.pointerMove(8, 4, false);
    session.pointerUp();

    expect(session.sampleColor(6, 4, true)).toBe('#FF3366FF');
    expect(session.state.canUndo).toBe(true);

    session.undo();
    expect(session.state.canRedo).toBe(true);
    session.redo();
    expect(session.sampleColor(6, 4, true)).toBe('#FF3366FF');

    const ramp = getShadingRamp('#3366FFFF', 7);
    expect(ramp).toHaveLength(7);

    const harmonies = getColorHarmonies('#3366FFFF');
    expect(harmonies.triadic).toHaveLength(2);

    const aseBytes = session.exportAseprite();
    expect(aseBytes.byteLength).toBeGreaterThan(128);

    const reloaded = SpriteTabSession.fromFileBytes('doc-reloaded', 'hero.aseprite', aseBytes);
    expect(reloaded.sampleColor(6, 4, true)).toBe('#FF3366FF');

    session.dispose();
    reloaded.dispose();
  });
});
