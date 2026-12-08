import { beforeAll, describe, expect, it } from 'vitest';
import { ERROR_CODES, EngineError, WasmSession, initEngine, parseEngineError, renderPreview } from '../engine';

const PNG_SIGNATURE = [0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a];

interface Summary {
  width: number;
  height: number;
  frames: number;
  layers: { id: number; name: string }[];
  palette_size: number;
}

function summaryOf(session: WasmSession): Summary {
  return JSON.parse(session.summary()) as Summary;
}

/** Runs `fn` and returns the EngineError it throws, failing the test if it does not throw. */
function engineErrorFrom(fn: () => unknown): EngineError {
  try {
    fn();
  } catch (e) {
    const err = parseEngineError(e);
    expect(err).toBeInstanceOf(EngineError);
    expect(err).toBeInstanceOf(Error);
    return err;
  }
  throw new Error('expected the call to throw');
}

const GRID_OP = {
  op: 'pixels_grid',
  target: { layer: 'Layer 1' },
  x: 2,
  y: 3,
  rows: ['ab', 'ba'],
  legend: { a: '#ff0000', b: '#0000ff' },
};

const PIXEL_READ = JSON.stringify({
  include: ['pixels'],
  pixels: { target: { layer: 'Layer 1' }, region: { x: 2, y: 3, w: 2, h: 2 } },
});

function pixelRows(session: WasmSession): string[] {
  const read = JSON.parse(session.read(PIXEL_READ)) as { pixels: { rows?: string[]; hex_rows?: string[][]; legend: Record<string, string> } };
  const grid = read.pixels;
  if (grid.rows) return grid.rows.map((row) => [...row].map((c) => grid.legend[c]).join(','));
  return (grid.hex_rows ?? []).map((row) => row.join(','));
}

function newSprite(): WasmSession {
  return WasmSession.create(JSON.stringify({ width: 16, height: 16 }));
}

describe('engine', () => {
  beforeAll(() => {
    initEngine();
  });

  it('initEngine is idempotent', () => {
    expect(() => initEngine()).not.toThrow();
  });

  it('creates a sprite, draws a grid, renders a PNG, and round trips save and load', () => {
    const session = newSprite();
    expect(summaryOf(session)).toMatchObject({ width: 16, height: 16, frames: 1 });

    const out = session.apply(JSON.stringify([GRID_OP]), 'draw grid');
    const result = JSON.parse(out.result_json) as { applied: number; summary: Summary };
    expect(result.applied).toBe(1);
    expect(result.summary.width).toBe(16);
    expect(out.undo_record).toBeInstanceOf(Uint8Array);
    expect(out.undo_record.length).toBeGreaterThan(0);

    const rendered = session.render(JSON.stringify({}));
    expect(rendered.png).toBeInstanceOf(Uint8Array);
    expect([...rendered.png.slice(0, 8)]).toEqual(PNG_SIGNATURE);
    expect(JSON.parse(rendered.meta_json)).toMatchObject({ frames: [0], scale: expect.any(Number) });

    const saved = session.save();
    expect(saved).toBeInstanceOf(Uint8Array);
    const loaded = WasmSession.load(saved);
    expect(loaded.summary()).toBe(session.summary());
    expect(pixelRows(loaded)).toEqual(pixelRows(session));
  });

  it('rejects an invalid op with a structured invalid_input error', () => {
    const session = newSprite();
    const before = session.summary();
    const err = engineErrorFrom(() =>
      session.apply(JSON.stringify([GRID_OP, { op: 'pixels', target: { layer: 'Layer 1' }, points: 'nope', color: '#fff' }]), null),
    );
    expect(err.code).toBe('invalid_input');
    expect(err.opIndex).toBe(1);
    expect(err.message).toContain('points');
    expect(session.summary()).toBe(before);
  });

  it('reports engine failures with code, opIndex, and details', () => {
    const session = newSprite();
    const err = engineErrorFrom(() => session.apply(JSON.stringify([{ op: 'delete_layer', layer: 'missing' }]), undefined));
    expect(err.code).toBe('layer_not_found');
    expect(err.opIndex).toBe(0);
    expect(err.details).toMatchObject({ layers: [{ name: 'Layer 1' }] });
  });

  it('reverts with an undo record and redoes with the inverse', () => {
    const session = newSprite();
    const blank = pixelRows(session);
    const out = session.apply(JSON.stringify([GRID_OP]), null);
    const drawn = pixelRows(session);
    expect(drawn).not.toEqual(blank);

    const undo = session.revert(out.undo_record);
    expect(JSON.parse(undo.summary_json)).toEqual(JSON.parse(session.summary()));
    expect(pixelRows(session)).toEqual(blank);
    expect(undo.inverse_record).toBeInstanceOf(Uint8Array);

    const redo = session.revert(undo.inverse_record);
    expect(pixelRows(session)).toEqual(drawn);
    expect(redo.inverse_record.length).toBeGreaterThan(0);

    const stale = engineErrorFrom(() => session.revert(undo.inverse_record));
    expect(stale.code).toBe('invalid_input');
    expect(pixelRows(session)).toEqual(drawn);
  });

  it('exports files and imports them back with warnings', () => {
    const session = newSprite();
    session.apply(JSON.stringify([GRID_OP]), null);
    const files = session.export(JSON.stringify({ format: 'png', filename: 'hero' }));
    expect(files).toHaveLength(1);
    const [file] = files;
    expect(file.name).toBe('hero.png');
    expect(file.mime).toBe('image/png');
    expect([...file.bytes.slice(0, 8)]).toEqual(PNG_SIGNATURE);

    const imported = WasmSession.import(file.bytes, JSON.stringify({ filename: 'hero.png' }));
    expect(Array.isArray(JSON.parse(imported.warnings_json))).toBe(true);
    const copy = imported.session;
    expect(summaryOf(copy)).toMatchObject({ width: 16, height: 16 });
    expect(pixelRows(copy)).toEqual(pixelRows(session));
  });

  it('renders a tag strip with metadata matching the PNG and the tag frames', () => {
    using session = newSprite();
    session.apply(
      JSON.stringify([
        { op: 'add_frame' },
        { op: 'add_frame' },
        { op: 'add_frame' },
        { op: 'add_tag', name: 'walk', from: 1, to: 3 },
        { op: 'rect', target: { layer: 'Layer 1', frame: 2 }, from: [4, 4], to: [9, 9], color: '#00ff00', filled: true },
      ]),
      null,
    );
    const preview = renderPreview(session, { frames: { tag: 'walk' }, layout: 'strip', scale: 4 });
    expect([...preview.png.slice(0, 8)]).toEqual(PNG_SIGNATURE);
    expect(preview.frames).toEqual([1, 2, 3]);
    expect(preview.scale).toBe(4);
    const view = new DataView(preview.png.buffer, preview.png.byteOffset);
    expect(preview.width).toBe(view.getUint32(16));
    expect(preview.height).toBe(view.getUint32(20));
    expect(preview.width).toBeGreaterThanOrEqual(3 * 16 * 4);
    expect(preview.height).toBeGreaterThanOrEqual(16 * 4);

    const single = renderPreview(session, { frames: 2, scale: 2, frame_labels: false, rulers: false });
    expect(single).toMatchObject({ frames: [2], scale: 2, width: 32, height: 32 });

    const err = engineErrorFrom(() => renderPreview(session, { frames: { tag: 'run' } }));
    expect(err.code).toBe('tag_not_found');
  });

  it('frees sessions explicitly when they are replaced', () => {
    const first = newSprite();
    const saved = first.save();
    first.free();
    const reloaded = WasmSession.load(saved);
    const imported = WasmSession.import(reloaded.export('{"format":"png"}')[0].bytes, '{}');
    reloaded.free();
    expect(summaryOf(imported.session).width).toBe(16);
    imported.session.free();
    expect(() => imported.session.summary()).toThrow();
  });

  it('applies a palette file as one undoable step', () => {
    const session = newSprite();
    const before = summaryOf(session).palette_size;
    const out = session.apply_palette_file(new TextEncoder().encode('ff0000\n00ff00\n0000ff\n'), 'hex');
    expect(JSON.parse(out.result_json).summary.palette_size).toBe(3);
    session.revert(out.undo_record);
    expect(summaryOf(session).palette_size).toBe(before);

    const bad = engineErrorFrom(() => session.apply_palette_file(new Uint8Array([1, 2, 3]), 'act'));
    expect(bad.code).toBe('invalid_input');
  });

  it('turns malformed input into EngineError and never traps', () => {
    const session = newSprite();
    session.apply(JSON.stringify([GRID_OP]), null);
    const healthy = session.summary();
    const garbage = new Uint8Array(4096).map((_, i) => (i * 131 + 7) & 0xff);
    const calls: [string, () => unknown][] = [
      ['create not json', () => WasmSession.create('{')],
      ['create wrong type', () => WasmSession.create('[]')],
      ['create huge', () => WasmSession.create(JSON.stringify({ width: 100000, height: 100000 }))],
      ['create zero', () => WasmSession.create(JSON.stringify({ width: 0, height: 1 }))],
      ['create trailing', () => WasmSession.create('{"width":1,"height":1} x')],
      ['load empty', () => WasmSession.load(new Uint8Array())],
      ['load garbage', () => WasmSession.load(garbage)],
      ['import garbage', () => WasmSession.import(garbage, '{}')],
      ['import bad spec', () => WasmSession.import(garbage, '{"format":"bmp"}')],
      ['import empty', () => WasmSession.import(new Uint8Array(), '{}')],
      ['apply not json', () => session.apply('not json', null)],
      ['apply object', () => session.apply('{}', null)],
      ['apply empty', () => session.apply('[]', null)],
      ['apply unknown op', () => session.apply('[{"op":"explode"}]', null)],
      ['apply wrong item', () => session.apply('[1]', null)],
      ['apply huge line', () => session.apply(JSON.stringify([{ op: 'line', target: { layer: 'Layer 1' }, from: [-2147483648, -2147483648], to: [2147483647, 2147483647], color: '#fff' }]), null)],
      ['apply non-ascii color', () => session.apply(JSON.stringify([{ op: 'pixels', target: { layer: 'Layer 1' }, points: [[0, 0]], color: '#ééé' }]), null)],
      ['apply bad frame', () => session.apply(JSON.stringify([{ op: 'pixels', target: { layer: 'Layer 1', frame: 99 }, points: [[0, 0]], color: '#fff' }]), null)],
      ['revert empty', () => session.revert(new Uint8Array())],
      ['revert garbage', () => session.revert(garbage)],
      ['revert magic only', () => session.revert(new TextEncoder().encode('SPUR\x01'))],
      ['render not json', () => session.render('nope')],
      ['render bad scale', () => session.render('{"scale":200}')],
      ['render bad frames', () => session.render('{"frames":[5]}')],
      ['read bad include', () => session.read('{"include":["everything"]}')],
      ['read bad region', () => session.read(JSON.stringify({ include: ['pixels'], pixels: { target: { layer: 'Layer 1' }, region: { x: 0, y: 0, w: 4000000000, h: 1 } } }))],
      ['export bad format', () => session.export('{"format":"bmp"}')],
      ['export bad scale', () => session.export('{"format":"png","scale":0}')],
      ['palette garbage', () => session.apply_palette_file(garbage, 'gpl')],
    ];
    for (const [name, call] of calls) {
      let err: EngineError | undefined;
      try {
        call();
      } catch (e) {
        expect(e, name).not.toBeInstanceOf(WebAssembly.RuntimeError);
        err = parseEngineError(e);
      }
      expect(err, name).toBeInstanceOf(EngineError);
      expect(err?.code, name).not.toBe('internal');
      expect(typeof err?.message, name).toBe('string');
    }
    expect(session.summary()).toBe(healthy);
    expect([...session.render('{}').png.slice(0, 8)]).toEqual(PNG_SIGNATURE);
  });

  it('parseEngineError handles strings, traps, and unknown values', () => {
    const fromJson = parseEngineError(JSON.stringify({ code: 'tag_not_found', message: 'No tag', op_index: 2, details: { tags: [] } }));
    expect(fromJson).toMatchObject({ code: 'tag_not_found', message: 'No tag', opIndex: 2, details: { tags: [] } });
    expect(fromJson.name).toBe('EngineError');

    const same = parseEngineError(fromJson);
    expect(same).toBe(fromJson);

    const trap = parseEngineError(new WebAssembly.RuntimeError('unreachable'));
    expect(trap.code).toBe('internal');
    expect(trap.message).toContain('unreachable');
    expect(trap.trapped).toBe(true);
    expect(fromJson.trapped).toBe(false);
    expect(JSON.parse(JSON.stringify(fromJson))).toEqual({ code: 'tag_not_found', message: 'No tag', op_index: 2, details: { tags: [] } });

    const unknown = parseEngineError(JSON.stringify({ code: 'exploded', message: 'Boom', op_index: 1, details: { x: 1 } }));
    expect(unknown).toMatchObject({ code: 'internal', message: 'Boom', opIndex: 1, details: { code: 'exploded', details: { x: 1 } } });
    for (const code of ERROR_CODES) {
      expect(parseEngineError(JSON.stringify({ code, message: 'm' })).code).toBe(code);
    }

    // An EngineError that crossed Workers RPC arrives as a plain Error with its own properties.
    const remote = Object.assign(new Error('No sprite'), { code: 'sprite_not_found', opIndex: 3, details: { trap: true } });
    expect(parseEngineError(remote)).toMatchObject({ code: 'sprite_not_found', message: 'No sprite', opIndex: 3, details: { trap: true } });
    const remoteTrap = parseEngineError(Object.assign(new Error('trap'), { code: 'internal', details: { trap: true } }));
    expect(remoteTrap.trapped).toBe(true);
    expect(parseEngineError(Object.assign(new Error('odd'), { code: 'exploded' })).code).toBe('internal');

    expect(parseEngineError('plain text').code).toBe('internal');
    expect(parseEngineError('{"message":"no code"}').code).toBe('internal');
    expect(parseEngineError(new TypeError('boom')).message).toContain('boom');
    expect(parseEngineError(42).code).toBe('internal');
  });
});

describe('engine is not served', () => {
  it('does not expose the wasm binary or glue as routes', async () => {
    const { exports } = await import('cloudflare:workers');
    for (const path of ['/sprite_engine_bg.wasm', '/pkg/sprite_engine_bg.wasm', '/sprite_engine.js', '/sprite_engine_bg.wasm.map']) {
      const res = await exports.default.fetch(`https://example.com${path}`);
      expect(res.status, path).toBe(404);
    }
  });
});
