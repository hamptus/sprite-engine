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
    // Double dispose is a safe idempotent no-op
    session.dispose();
    reloaded.dispose();
  });

  it('tracks persistence revisions, multi-scope FX, Nearest floating state, and non-destructive cancel', async () => {
    const wasmBytes = readFileSync(
      resolve(process.cwd(), 'src/client/wasm/pkg/sprite_wasm_bg.wasm')
    );
    await ensureWasmInitialized(wasmBytes);

    const session = SpriteTabSession.createNew('doc-rev', 'RevCheck', 8, 8, 'rgba');
    expect(session.dirty).toBe(false);
    expect(session.hasUnpersistedChanges()).toBe(false);

    const settings = createDefaultToolSettings();
    settings.tool = 'pencil';
    settings.primary = '#102030FF';
    session.pointerDown(2, 2, settings, false);
    session.pointerUp();

    expect(session.dirty).toBe(true);
    expect(session.hasUnpersistedChanges()).toBe(true);
    session.markPersisted();
    expect(session.hasUnpersistedChanges()).toBe(false);
    expect(session.dirty).toBe(true);
    session.markSaved();
    expect(session.dirty).toBe(false);

    // Frame playback does not mark document dirty or unpersisted
    session.addFrame(100);
    session.markPersisted();
    session.markSaved();
    session.setActiveFrame(1);
    expect(session.dirty).toBe(false);
    expect(session.hasUnpersistedChanges()).toBe(false);

    // Paint frame 1 so both frames have pixels, then apply Invert across all_frames
    session.pointerDown(3, 3, settings, false);
    session.pointerUp();
    session.setActiveFrame(0);

    const previewAll = session.previewFxRgba({ type: 'invert' }, 'all_frames');
    expect(previewAll.byteLength).toBe(8 * 8 * 4);
    session.applyFx({ type: 'invert' }, 'all_frames');
    expect(session.sampleColor(2, 2, true)).toBe('#EFDFCFFF');
    session.setActiveFrame(1);
    expect(session.sampleColor(3, 3, true)).toBe('#EFDFCFFF');

    // Select & move lifts floating pixels, serializes Nearest accurately, and cancel restores pixels
    session.selectAll();
    const moveSettings = { ...settings, tool: 'move' as const };
    session.pointerDown(3, 3, moveSettings, false);
    session.pointerMove(5, 5, false);
    session.pointerUp();

    expect(session.state.floating).not.toBeNull();
    session.updateFloatingTransform(5, 5, 1, 1, 0, 'nearest');
    expect(session.state.floating?.algorithm).toBe('Nearest');

    session.cancelFloating();
    expect(session.state.floating).toBeNull();
    expect(session.sampleColor(3, 3, true)).toBe('#EFDFCFFF');

    session.dispose();
  });
});
