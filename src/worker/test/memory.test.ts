// Measures the engine's WebAssembly memory at the sprite caps. Production isolates have 128 MB, may
// run several sprites of one class on a shared engine instance, and WebAssembly memory never
// shrinks, so the engine's high-water mark for one sprite at the caps must leave room for the rest.
// workerd in tests does not enforce the isolate limit, so this test measures it instead.
//
// This file holds only this test, so the engine instance it measures starts fresh.

import { describe, expect, it } from 'vitest';
import { WasmSession, initEngine, wasmMemoryBytes } from '../engine';

const MIB = 1024 * 1024;
/** Most linear memory the engine may reach for one sprite at the caps. */
const MEMORY_BUDGET = 80 * MIB;

const NOISE_ALPHABET = 'abcdefghijklmnopqrstuvwxyzABCDEFGHIJKLMNOPQRSTUVWXYZ0123456789';
const NOISE_LEGEND: Record<string, string> = Object.fromEntries(
  [...NOISE_ALPHABET].map((c, i) => [c, `#${(i * 4).toString(16).padStart(2, '0')}${(255 - i * 3).toString(16).padStart(2, '0')}${(i * 2 + 7).toString(16).padStart(2, '0')}`]),
);

/** One 1024x1024 frame of seeded noise, as 16 `pixels_grid` strips of 64 rows. */
function noiseFrame(frame: number, seed: number): object[] {
  const rand = () => {
    seed = (seed * 1103515245 + 12345) & 0x7fffffff;
    return seed;
  };
  const ops: object[] = [];
  for (let strip = 0; strip < 16; strip++) {
    const rows: string[] = [];
    for (let y = 0; y < 64; y++) {
      const codes = new Array<number>(1024);
      for (let x = 0; x < 1024; x++) codes[x] = NOISE_ALPHABET.charCodeAt(rand() % NOISE_ALPHABET.length);
      rows.push(String.fromCharCode(...codes));
    }
    ops.push({ op: 'pixels_grid', target: { layer: 'Layer 1', frame }, x: 0, y: strip * 64, rows, legend: NOISE_LEGEND });
  }
  return ops;
}

describe('engine memory', () => {
  it('stays_under_80_mib_for_a_sprite_at_the_caps', () => {
    initEngine();
    const baseline = wasmMemoryBytes();
    const marks: Record<string, number> = { baseline };
    const mark = (name: string) => {
      marks[name] = wasmMemoryBytes();
    };

    // 1024x1024 with 8 distinct noisy frames: exactly the 32 MB pixel cap.
    const session = WasmSession.create(JSON.stringify({ width: 1024, height: 1024 }));
    const records: Uint8Array[] = [];
    records.push(session.apply(JSON.stringify(Array.from({ length: 7 }, () => ({ op: 'add_frame' }))), null).undo_record);
    for (let f = 0; f < 8; f++) records.push(session.apply(JSON.stringify(noiseFrame(f, 1000 + f)), `noise ${f}`).undo_record);
    const summary = JSON.parse(session.summary()) as { cel_bytes: number; frames: number };
    expect(summary.frames).toBe(8);
    expect(summary.cel_bytes).toBe(32 * MIB);
    mark('created');

    // Several edits, each saved as the Durable Object does after every edit.
    records.push(session.apply(JSON.stringify([{ op: 'flip', target: { layer: 'Layer 1', frame: 0 }, axis: 'horizontal' }]), null).undo_record);
    mark('flip');
    session.save_chunks();
    mark('save1');
    records.push(session.apply(JSON.stringify([{ op: 'hsv', target: { layer: 'Layer 1', frame: 1 }, hue: 30 }]), null).undo_record);
    mark('hsv');
    session.save_chunks();
    mark('save2');
    records.push(session.apply(JSON.stringify([{ op: 'rect', target: { layer: 'Layer 1', frame: 2 }, from: [10, 10], to: [900, 900], color: '#ff0000', filled: true }]), null).undo_record);
    mark('edited');

    const chunks = session.save_chunks();
    mark('saved');
    const saved = new Uint8Array(chunks.reduce((n, c) => n + c.byteLength, 0));
    chunks.reduce((at, c) => (saved.set(c, at), at + c.byteLength), 0);
    session.free();

    // A fresh load, as after eviction, then an undo and a save.
    const loaded = WasmSession.load(saved);
    mark('loaded');
    loaded.revert(records[records.length - 1]!);
    loaded.save_chunks();
    mark('undone');

    // A sprite sheet within the limits: 4 frames in a 2048x2048 grid.
    const files = loaded.export(JSON.stringify({ format: 'sheet', frames: { from: 0, to: 3 }, sheet: { layout: { rows: { columns: 2 } } } }));
    expect(files.map((f) => f.name)).toEqual(['Sprite.png', 'Sprite.json']);
    mark('exported');

    // One SVG of a noisy frame is about 60 MB (one rect per pixel run). It streams out in pieces,
    // so it never sits whole in engine memory.
    const job = loaded.export_job(JSON.stringify({ format: 'svg', frames: [3] }));
    const svg = job.next()!;
    expect(svg.bytes).toBeUndefined();
    let streamed = 0;
    for (let piece = job.piece(); piece; piece = job.piece()) streamed += piece.byteLength;
    expect(streamed).toBe(svg.size);
    expect(svg.size).toBeGreaterThan(50 * MIB);
    expect(job.next()).toBeUndefined();
    job.free();
    mark('svg_streamed');
    loaded.free();

    const peak = wasmMemoryBytes();
    console.log(JSON.stringify({ event: 'engine_memory', save_bytes: saved.byteLength, ...Object.fromEntries(Object.entries(marks).map(([k, v]) => [`${k}_mib`, +(v / MIB).toFixed(1)])), peak_mib: +(peak / MIB).toFixed(1) }));
    expect(peak).toBeLessThan(MEMORY_BUDGET);
  }, 120_000);
});
