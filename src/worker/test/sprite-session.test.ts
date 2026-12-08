import { env } from 'cloudflare:workers';
import { evictDurableObject, runDurableObjectAlarm, runInDurableObject } from 'cloudflare:test';
import { describe, expect, it, vi } from 'vitest';
import { EngineError, WasmSession, parseEngineError } from '../engine';
import type { KeyIndex } from '../key-index';
import { CHUNK_BYTES, INDEX_TOUCH_MS, INLINE_RECORD_BYTES, type Op, type SpriteSession } from '../sprite-session';

const PNG_SIGNATURE = [0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a];
const DAY_MS = 24 * 60 * 60 * 1000;

let counter = 0;

/** A fresh sprite id and its Durable Object stub. Every test uses its own sprite. */
function newSprite(keyId = 'key_test') {
  counter += 1;
  const spriteId = `spr_${Date.now().toString(36)}_${counter}`;
  const stub = env.SPRITE_SESSION.get(env.SPRITE_SESSION.idFromName(`${keyId}:${spriteId}`));
  return { keyId, spriteId, stub };
}

function keyIndex(keyId: string) {
  return env.KEY_INDEX.get(env.KEY_INDEX.idFromName(keyId));
}

function addLayer(name: string): Op {
  return { op: 'add_layer', name };
}

function grid(layer: string, rows: string[], legend: Record<string, string>, frame = 0, y = 0): Op {
  return { op: 'pixels_grid', target: { layer, frame }, x: 0, y, rows, legend };
}

/** The stored document bytes, joined from their chunk rows. */
async function storedDoc(stub: DurableObjectStub<SpriteSession>): Promise<Uint8Array> {
  return runInDurableObject(stub, (_instance, state) => {
    const parts = state.storage.sql
      .exec<{ data: ArrayBuffer }>('SELECT data FROM doc_chunks ORDER BY seq')
      .toArray()
      .map((row) => new Uint8Array(row.data));
    const out = new Uint8Array(parts.reduce((n, p) => n + p.length, 0));
    let at = 0;
    for (const p of parts) {
      out.set(p, at);
      at += p.length;
    }
    return out;
  });
}

/** SHA-256 of the stored document, for comparing documents too large for a readable diff. */
async function docDigest(stub: DurableObjectStub<SpriteSession>): Promise<string> {
  const bytes = await storedDoc(stub);
  const hash = new Uint8Array(await crypto.subtle.digest('SHA-256', bytes));
  return `${bytes.length}:${[...hash].map((b) => b.toString(16).padStart(2, '0')).join('')}`;
}

/** Rows of a second layer that bring a full 1024x1024 noise record just under 1 MiB. */
const EXTRA_ROWS = 118;

const NOISE_ALPHABET = 'abcdefghijklmnopqrstuvwxyzABCDEFGHIJKLMNOPQRSTUVWXYZ0123456789';
const NOISE_LEGEND: Record<string, string> = Object.fromEntries(
  [...NOISE_ALPHABET].map((c, i) => [c, `#${(i * 4).toString(16).padStart(2, '0')}${(255 - i * 3).toString(16).padStart(2, '0')}${(i * 2 + 7).toString(16).padStart(2, '0')}`]),
);

/** Ops that cover a `width` x `height` area of a layer with seeded noise, in 65536-cell strips. */
function noiseOps(layer: string, width: number, height: number, seed: number): Op[] {
  const rand = () => {
    seed = (seed * 1103515245 + 12345) & 0x7fffffff;
    return seed;
  };
  const stripRows = Math.max(1, Math.floor(65536 / width));
  const ops: Op[] = [];
  for (let y0 = 0; y0 < height; y0 += stripRows) {
    const rows: string[] = [];
    for (let y = y0; y < Math.min(height, y0 + stripRows); y++) {
      const codes = new Array<number>(width);
      for (let x = 0; x < width; x++) codes[x] = NOISE_ALPHABET.charCodeAt(rand() % NOISE_ALPHABET.length);
      rows.push(String.fromCharCode(...codes));
    }
    ops.push(grid(layer, rows, NOISE_LEGEND, 0, y0));
  }
  return ops;
}

interface RecordStorage {
  undo_len: number | null;
  undo_parts: number;
  redo_len: number | null;
  redo_parts: number;
  chunk_bytes: number;
}

async function recordStorage(stub: DurableObjectStub<SpriteSession>, seq: number): Promise<RecordStorage> {
  return runInDurableObject(stub, (_i, state) => {
    const row = state.storage.sql
      .exec<{ undo_len: number | null; undo_parts: number; redo_len: number | null; redo_parts: number }>(
        'SELECT length(undo) AS undo_len, undo_parts, length(redo) AS redo_len, redo_parts FROM history WHERE seq = ?',
        seq,
      )
      .one();
    const chunk = state.storage.sql.exec<{ n: number | null }>('SELECT sum(length(data)) AS n FROM record_chunks WHERE seq = ?', seq).one();
    return { ...row, chunk_bytes: chunk.n ?? 0 };
  });
}

async function metaValue(stub: DurableObjectStub<SpriteSession>, key: string): Promise<string | undefined> {
  return runInDurableObject(stub, (_instance, state) => {
    const rows = state.storage.sql.exec<{ value: string }>('SELECT value FROM meta WHERE key = ?', key).toArray();
    return rows[0]?.value;
  });
}

/** The error a promise rejects with, as an `EngineError` (RPC drops the class, not the wire data). */
async function rejection(p: Promise<unknown>): Promise<EngineError> {
  try {
    await p;
  } catch (e) {
    return parseEngineError(e);
  }
  throw new Error('expected the call to reject');
}

describe('SpriteSession', () => {
  it('create_apply_summary', async () => {
    const { keyId, spriteId, stub } = newSprite();
    const created = await stub.create(keyId, spriteId, { width: 16, height: 16, name: 'hero' });
    expect(created).toMatchObject({ width: 16, height: 16, frames: 1 });
    expect(created.layers).toHaveLength(1);

    const out = await stub.apply([addLayer('ink'), grid('ink', ['ab'], { a: '#ff0000', b: '#0000ff' })], 'draw', {});
    expect(out.result.applied).toBe(2);
    expect(out.result.summary.layers.map((l) => l.name)).toContain('ink');
    expect(out.preview).toBeDefined();
    expect([...out.preview!.png.slice(0, 8)]).toEqual(PNG_SIGNATURE);
    expect(out.preview!.width).toBeGreaterThan(0);

    const summary = await stub.summary();
    expect(summary).toEqual(out.result.summary);
    expect(await stub.history()).toEqual({ labels: ['draw'], cursor: 1, can_undo: true, can_redo: false });

    const read = await stub.read({ include: ['pixels'], pixels: { target: { layer: 'ink' }, region: { x: 0, y: 0, w: 2, h: 1 } } });
    expect(read.pixels?.rows).toEqual(['ab']);

    const files = await stub.exportFiles({ format: 'png' });
    expect(files[0]!.name).toBe('hero.png');
    expect(files[0]!.path.startsWith(`exports/${keyId}/${spriteId}/exp_`)).toBe(true);
    const stored = new Uint8Array(await (await env.FILES.get(files[0]!.path))!.arrayBuffer());
    expect(stored.byteLength).toBe(files[0]!.size);
    expect([...stored.slice(0, 8)]).toEqual(PNG_SIGNATURE);
  });

  it('state_survives_eviction', async () => {
    const { keyId, spriteId, stub } = newSprite();
    await stub.create(keyId, spriteId, { width: 8, height: 8 });
    await stub.apply([addLayer('a')], 'batch a');
    const afterA = await storedDoc(stub);
    const summaryA = await stub.summary();
    await stub.apply([grid('a', ['xy', 'yx'], { x: '#112233', y: '#445566' })], 'batch b');
    await stub.apply([addLayer('c')], 'batch c');
    const afterC = await storedDoc(stub);
    const summaryC = await stub.summary();
    const renderC = await stub.render({ scale: 2 });

    await evictDurableObject(stub);

    expect(await stub.summary()).toEqual(summaryC);
    const reloaded = await stub.render({ scale: 2 });
    expect(reloaded.png).toEqual(renderC.png);

    const u1 = await stub.undo();
    expect(u1).toMatchObject({ undone: true, label: 'batch c' });
    await evictDurableObject(stub);
    const u2 = await stub.undo();
    expect(u2).toMatchObject({ undone: true, label: 'batch b' });
    expect(u2.summary).toEqual(summaryA);
    expect(await storedDoc(stub)).toEqual(afterA);
    expect(await stub.history()).toEqual({ labels: ['batch a', 'batch b', 'batch c'], cursor: 1, can_undo: true, can_redo: true });

    await evictDurableObject(stub);
    expect((await stub.redo()).label).toBe('batch b');
    const r2 = await stub.redo();
    expect(r2).toMatchObject({ undone: true, label: 'batch c' });
    expect(r2.summary).toEqual(summaryC);
    expect(await storedDoc(stub)).toEqual(afterC);
    expect((await stub.render({ scale: 2 })).png).toEqual(renderC.png);
  });

  it('undo_after_eviction_restores_exact_pre_edit_bytes', async () => {
    const { keyId, spriteId, stub } = newSprite();
    await stub.create(keyId, spriteId, { width: 12, height: 10, background: '#203040' });
    const before = await storedDoc(stub);
    expect(before.length).toBeGreaterThan(0);

    await stub.apply([grid('Background', ['ab', 'ba'], { a: '#ff0000', b: '#00ff00' }), addLayer('top')], 'edit');
    expect(await storedDoc(stub)).not.toEqual(before);

    // The record used below must come from storage: the in-memory session is gone.
    await evictDurableObject(stub);
    const undone = await stub.undo();
    expect(undone.undone).toBe(true);
    expect(await storedDoc(stub)).toEqual(before);
  });

  it('undo_on_fresh_sprite_reports_history_empty', async () => {
    const { keyId, spriteId, stub } = newSprite();
    const created = await stub.create(keyId, spriteId, { width: 4, height: 4 });
    expect(await stub.undo()).toEqual({ undone: false, reason: 'history_empty', summary: created });
    expect(await stub.redo()).toEqual({ undone: false, reason: 'nothing_to_redo', summary: created });
    expect(await stub.history()).toEqual({ labels: [], cursor: 0, can_undo: false, can_redo: false });
  });

  it('new_edit_after_undo_discards_redo', async () => {
    const { keyId, spriteId, stub } = newSprite();
    await stub.create(keyId, spriteId, { width: 4, height: 4 });
    await stub.apply([addLayer('a')], 'A');
    await stub.apply([addLayer('b')], 'B');
    await stub.undo();
    expect(await stub.history()).toEqual({ labels: ['A', 'B'], cursor: 1, can_undo: true, can_redo: true });
    await stub.apply([addLayer('c')], 'C');
    expect(await stub.history()).toEqual({ labels: ['A', 'C'], cursor: 2, can_undo: true, can_redo: false });
    expect((await stub.redo()).reason).toBe('nothing_to_redo');
    const names = (await stub.summary()).layers.map((l) => l.name);
    expect(names).toEqual(['Layer 1', 'a', 'c']);

    const historyRows = await runInDurableObject(stub, (_i, state) => state.storage.sql.exec('SELECT seq FROM history').toArray().length);
    expect(historyRows).toBe(2);
  });

  it('default_labels_follow_the_engine', async () => {
    const { keyId, spriteId, stub } = newSprite();
    await stub.create(keyId, spriteId, { width: 4, height: 4 });
    await stub.apply([addLayer('a')]);
    await stub.apply([addLayer('b'), addLayer('c'), addLayer('d')]);
    expect((await stub.history()).labels).toEqual(['add_layer', 'add_layer + 2 more']);
  });

  it('history_trims_to_100', async () => {
    const { keyId, spriteId, stub } = newSprite();
    const layerId = (await stub.create(keyId, spriteId, { width: 4, height: 4 })).layers[0]!.id;
    for (let i = 0; i < 105; i++) {
      await stub.apply([{ op: 'rename_layer', layer: layerId, name: `name ${i}` }], `edit ${i}`);
    }
    const history = await stub.history();
    expect(history.labels).toHaveLength(100);
    expect(history.labels[0]).toBe('edit 5');
    expect(history.labels[99]).toBe('edit 104');
    expect(history.cursor).toBe(100);

    await evictDurableObject(stub);
    for (let i = 0; i < 100; i++) {
      expect((await stub.undo()).undone).toBe(true);
    }
    expect(await stub.undo()).toMatchObject({ undone: false, reason: 'history_empty' });
    expect((await stub.summary()).layers[0]!.name).toBe('name 4');
  });

  it('concurrent_applies_both_persist', async () => {
    const { keyId, spriteId, stub } = newSprite();
    await stub.create(keyId, spriteId, { width: 4, height: 4 });
    await Promise.all([stub.apply([addLayer('left')], 'left'), stub.apply([addLayer('right')], 'right')]);
    await evictDurableObject(stub);
    const names = (await stub.summary()).layers.map((l) => l.name);
    expect(names).toContain('left');
    expect(names).toContain('right');
    expect((await stub.history()).labels).toHaveLength(2);
    await stub.undo();
    await stub.undo();
    expect((await stub.summary()).layers.map((l) => l.name)).toEqual(['Layer 1']);
  });

  it('large_doc_chunks_roundtrip', async () => {
    const { keyId, spriteId, stub } = newSprite();
    await stub.create(keyId, spriteId, { width: 1024, height: 1024 });
    const alphabet = 'abcdefghijklmnopqrstuvwxyzABCDEFGHIJKLMNOPQRSTUVWXYZ0123456789';
    const legend: Record<string, string> = {};
    for (let i = 0; i < alphabet.length; i++) {
      legend[alphabet[i]!] = `#${(i * 4).toString(16).padStart(2, '0')}${(255 - i * 3).toString(16).padStart(2, '0')}${(i * 2 + 7).toString(16).padStart(2, '0')}`;
    }
    let seed = 12345;
    const rand = () => {
      seed = (seed * 1103515245 + 12345) & 0x7fffffff;
      return seed;
    };
    const ops: Op[] = [];
    for (let f = 1; f < 8; f++) ops.push({ op: 'add_frame' });
    // A grid op takes at most 65536 cells, so each frame is drawn as 16 strips of 64 rows.
    for (let f = 0; f < 8; f++) {
      for (let strip = 0; strip < 16; strip++) {
        const rows: string[] = [];
        for (let y = 0; y < 64; y++) {
          const codes = new Array<number>(1024);
          for (let x = 0; x < 1024; x++) codes[x] = alphabet.charCodeAt(rand() % alphabet.length);
          rows.push(String.fromCharCode(...codes));
        }
        ops.push(grid('Layer 1', rows, legend, f, strip * 64));
      }
    }
    await stub.apply(ops, 'noise');

    const chunkRows = await runInDurableObject(stub, (_i, state) => state.storage.sql.exec('SELECT seq FROM doc_chunks').toArray().length);
    expect(chunkRows).toBeGreaterThan(1);
    const stored = await docDigest(stub);

    const regions = [0, 3, 7].map((frame) => ({ include: ['pixels'], pixels: { target: { layer: 'Layer 1', frame }, region: { x: 960, y: 960, w: 64, h: 64 } } }));
    const before = await Promise.all(regions.map((r) => stub.read(r)));
    const summary = await stub.summary();

    await evictDurableObject(stub);
    expect(await stub.summary()).toEqual(summary);
    for (let i = 0; i < regions.length; i++) {
      expect(await stub.read(regions[i]!)).toEqual(before[i]);
    }

    // Undo then redo: the redo record holds every noise cel, so it is chunked too.
    await stub.undo();
    const recordChunks = await runInDurableObject(stub, (_i, state) => state.storage.sql.exec("SELECT part FROM record_chunks WHERE kind = 'redo'").toArray().length);
    expect(recordChunks).toBeGreaterThan(1);
    await evictDurableObject(stub);
    await stub.redo();
    expect(await docDigest(stub)).toBe(stored);
    expect(await stub.read(regions[2]!)).toEqual(before[2]);
  }, 60_000);

  // A row holding an inline undo and an inline redo of almost 1 MiB each passed the 2 MB row limit,
  // so the undo transaction failed on every retry and history below it was stuck. Each case draws
  // noise twice over a full layer plus `extra` rows of a second layer, so both records of the
  // second edit are about the same size.
  for (const [name, width, height, extra, inline] of [
    ['record_pair_just_under_one_mib_undoes_and_redoes', 1024, 1024, EXTRA_ROWS, false],
    ['record_pair_under_the_inline_limit_stays_inline', 340, 340, 0, true],
  ] as const) {
    it(name, async () => {
      const { keyId, spriteId, stub } = newSprite();
      await stub.create(keyId, spriteId, { width, height });
      await stub.apply([addLayer('more')], 'layer');
      const draw = (seed: number) => [...noiseOps('Layer 1', width, height, seed), ...(extra ? noiseOps('more', width, extra, seed + 100) : [])];
      await stub.apply(draw(1), 'noise a');
      const afterA = await docDigest(stub);
      await stub.apply(draw(2), 'noise b');
      const before = await recordStorage(stub, 3);
      const size = (before.undo_len ?? 0) + before.chunk_bytes;
      if (inline) {
        expect(size).toBeLessThanOrEqual(INLINE_RECORD_BYTES);
        expect(before).toMatchObject({ undo_len: size, undo_parts: 0 });
      } else {
        expect(size).toBeGreaterThan(CHUNK_BYTES - 16 * 1024);
        expect(size).toBeLessThanOrEqual(CHUNK_BYTES);
        expect(before).toMatchObject({ undo_len: null, undo_parts: 1, chunk_bytes: size });
      }

      expect((await stub.undo()).undone).toBe(true);
      expect(await docDigest(stub)).toBe(afterA);
      const undone = await recordStorage(stub, 3);
      expect(undone.undo_len).toBeNull();
      expect(undone.undo_parts).toBe(0);
      if (inline) expect(undone).toMatchObject({ redo_parts: 0, redo_len: expect.any(Number) });
      else expect(undone).toMatchObject({ redo_len: null, redo_parts: 1 });

      await evictDurableObject(stub);
      expect((await stub.redo()).undone).toBe(true);
      expect((await stub.undo()).undone).toBe(true);
      expect((await stub.undo()).label).toBe('noise a');
    }, 60_000);
  }

  it('reads_refresh_the_index_at_most_hourly', async () => {
    const { keyId, spriteId, stub } = newSprite(`key_read_touch_${Date.now()}`);
    await stub.create(keyId, spriteId, { width: 4, height: 4 });
    const old = '2000-01-01T00:00:00.000Z';
    const ageEntry = () =>
      runInDurableObject(keyIndex(keyId), (_i, state) => {
        state.storage.sql.exec('UPDATE sprites SET last_used_at = ? WHERE sprite_id = ?', old, spriteId);
      });
    const lastUsed = async () => (await keyIndex(keyId).list()).find((e) => e.sprite_id === spriteId)!.last_used_at;

    // Touched just now by create, so a read does not touch again.
    await ageEntry();
    await stub.summary();
    expect(await lastUsed()).toBe(old);

    // Over an hour since the last touch: a read refreshes the entry.
    await runInDurableObject(stub, (_i, state) => {
      state.storage.sql.exec("UPDATE meta SET value = ? WHERE key = 'index_touched_at'", String(Date.now() - INDEX_TOUCH_MS - 1000));
    });
    await stub.render({});
    expect(Date.parse(await lastUsed())).toBeGreaterThan(Date.now() - 60_000);

    // Edits always touch.
    await ageEntry();
    await stub.apply([addLayer('x')]);
    expect(Date.parse(await lastUsed())).toBeGreaterThan(Date.now() - 60_000);
  });

  it('failed_index_add_is_logged_and_repaired_by_a_later_call', async () => {
    const { keyId, spriteId, stub } = newSprite(`key_repair_${Date.now()}`);
    const errors = vi.spyOn(console, 'error').mockImplementation(() => {});
    try {
      await runInDurableObject(stub, async (instance) => {
        const internals = instance as unknown as { keyIndex: (k: string) => unknown };
        const real = internals.keyIndex.bind(instance);
        internals.keyIndex = () => ({
          add: () => Promise.reject(new Error('index down')),
          touch: () => Promise.reject(new Error('index down')),
          remove: () => Promise.resolve(),
        });
        try {
          expect((await instance.create(keyId, spriteId, { width: 4, height: 4, name: 'lost' })).width).toBe(4);
        } finally {
          internals.keyIndex = real;
        }
      });
      expect(errors).toHaveBeenCalledWith(expect.stringContaining('key_index_sync_failed'));
    } finally {
      errors.mockRestore();
    }
    expect(await keyIndex(keyId).list()).toEqual([]);

    // Any later call relists it, even a read inside the hourly window.
    await stub.summary();
    expect(await keyIndex(keyId).list()).toMatchObject([{ sprite_id: spriteId, name: 'lost', width: 4 }]);

    // An entry removed elsewhere is re-added on the next edit, and a create on the existing id
    // relists it before refusing.
    await keyIndex(keyId).remove(spriteId);
    await stub.apply([addLayer('y')]);
    expect((await keyIndex(keyId).list()).map((e) => e.sprite_id)).toEqual([spriteId]);
    await keyIndex(keyId).remove(spriteId);
    await runInDurableObject(stub, (_i, state) => {
      state.storage.sql.exec("DELETE FROM meta WHERE key = 'index_listed'");
    });
    expect((await rejection(stub.create(keyId, spriteId, { width: 4, height: 4 }))).code).toBe('invalid_input');
    expect((await keyIndex(keyId).list()).map((e) => e.sprite_id)).toEqual([spriteId]);
  });

  it('alarm_deletes_idle_sprite_and_index_entry', async () => {
    const { keyId, spriteId, stub } = newSprite('key_alarm');
    await stub.create(keyId, spriteId, { width: 4, height: 4, name: 'old' });
    expect((await keyIndex(keyId).list()).map((e) => e.sprite_id)).toContain(spriteId);

    // A recent sprite survives its alarm and gets a new one.
    expect(await runDurableObjectAlarm(stub)).toBe(true);
    expect((await stub.summary()).width).toBe(4);
    const alarm = await runInDurableObject(stub, (_i, state) => state.storage.getAlarm());
    expect(alarm).toBeGreaterThan(Date.now() + 29 * DAY_MS);

    await runInDurableObject(stub, (_i, state) => {
      state.storage.sql.exec("UPDATE meta SET value = ? WHERE key = 'last_used_at'", String(Date.now() - 31 * DAY_MS));
    });
    expect(await runDurableObjectAlarm(stub)).toBe(true);

    expect((await rejection(stub.summary())).code).toBe('sprite_not_found');
    expect((await keyIndex(keyId).list()).map((e) => e.sprite_id)).not.toContain(spriteId);
    const tables = await runInDurableObject(stub, (_i, state) =>
      state.storage.sql.exec("SELECT name FROM sqlite_master WHERE type = 'table' AND name NOT LIKE '\\_%' ESCAPE '\\'").toArray(),
    );
    expect(tables).toEqual([]);
  });

  it('every_call_refreshes_last_used_and_alarm', async () => {
    const { keyId, spriteId, stub } = newSprite();
    await stub.create(keyId, spriteId, { width: 4, height: 4 });
    await runInDurableObject(stub, async (_i, state) => {
      state.storage.sql.exec("UPDATE meta SET value = '0' WHERE key = 'last_used_at'");
      await state.storage.deleteAlarm();
    });
    await stub.render({});
    expect(Number(await metaValue(stub, 'last_used_at'))).toBeGreaterThan(Date.now() - 60_000);
    const alarm = await runInDurableObject(stub, (_i, state) => state.storage.getAlarm());
    expect(alarm).toBeGreaterThan(Date.now() + 29 * DAY_MS);
  });

  it('drawing_edits_touch_the_key_index_at_most_once_a_minute', async () => {
    const { keyId, spriteId, stub } = newSprite();
    await stub.create(keyId, spriteId, { width: 4, height: 4 });
    const touchedAt = async () => Number(await metaValue(stub, 'index_touched_at'));
    const draw = () => stub.apply([{ op: 'pixels', target: { layer: 'Layer 1' }, points: [[0, 0]], color: '#ff0000' }]);
    const created = await touchedAt();
    await runInDurableObject(stub, (_i, state) => void state.storage.sql.exec("UPDATE meta SET value = ? WHERE key = 'index_touched_at'", String(created - 1000)));
    // A drawing batch a second after the last touch leaves the index alone.
    await draw();
    expect(await touchedAt()).toBe(created - 1000);
    // A batch that changes what the list shows updates it at once.
    await stub.apply([addLayer('ink')]);
    expect(await touchedAt()).toBeGreaterThanOrEqual(created);
    // So does any edit once the last touch is over a minute old.
    await runInDurableObject(stub, (_i, state) => void state.storage.sql.exec("UPDATE meta SET value = '1' WHERE key = 'index_touched_at'"));
    await draw();
    expect(await touchedAt()).toBeGreaterThan(1);
  });

  it('unknown_sprite_errors_sprite_not_found', async () => {
    const { stub } = newSprite();
    const calls = [
      () => stub.summary(),
      () => stub.apply([addLayer('x')]),
      () => stub.undo(),
      () => stub.redo(),
      () => stub.history(),
      () => stub.render({}),
      () => stub.read({}),
      () => stub.exportFiles({ format: 'png' }),
      () => stub.destroy(),
    ];
    for (const call of calls) {
      const err = await rejection(call());
      expect(err.code).toBe('sprite_not_found');
      expect(err.message).toMatch(/sprite/i);
    }
  });

  it('destroy_deletes_sprite_and_index_entry', async () => {
    const { keyId, spriteId, stub } = newSprite('key_destroy');
    await stub.create(keyId, spriteId, { width: 4, height: 4 });
    await stub.apply([addLayer('a')]);
    await stub.destroy();
    expect((await rejection(stub.summary())).code).toBe('sprite_not_found');
    expect(await keyIndex(keyId).list()).toEqual([]);
    expect(await runInDurableObject(stub, (_i, state) => state.storage.getAlarm())).toBeNull();
    // The id can be reused for a new sprite.
    expect((await stub.create(keyId, spriteId, { width: 2, height: 2 })).width).toBe(2);
  });

  it('create_twice_is_rejected', async () => {
    const { keyId, spriteId, stub } = newSprite();
    await stub.create(keyId, spriteId, { width: 4, height: 4 });
    expect((await rejection(stub.create(keyId, spriteId, { width: 8, height: 8 }))).code).toBe('invalid_input');
    expect((await stub.summary()).width).toBe(4);
  });

  it('engine_errors_keep_code_and_op_index_and_change_nothing', async () => {
    const { keyId, spriteId, stub } = newSprite();
    await stub.create(keyId, spriteId, { width: 4, height: 4 });
    const before = await storedDoc(stub);
    const err = await rejection(stub.apply([addLayer('ok'), { op: 'rename_layer', layer: 'missing', name: 'x' }]));
    expect(err.code).toBe('layer_not_found');
    expect(err.opIndex).toBe(1);
    expect(await storedDoc(stub)).toEqual(before);
    expect(await stub.history()).toEqual({ labels: [], cursor: 0, can_undo: false, can_redo: false });
    expect((await rejection(stub.create('k', 's', { width: 0, height: 4 }))).code).not.toBe('sprite_not_found');
  });

  it('import_file_and_palette_file', async () => {
    const source = newSprite();
    await source.stub.create(source.keyId, source.spriteId, { width: 6, height: 5 });
    await source.stub.apply([grid('Layer 1', ['ab'], { a: '#ff0000', b: '#00ff00' })]);
    const [file] = await source.stub.exportFiles({ format: 'aseprite' });
    const bytes = new Uint8Array(await (await env.FILES.get(file!.path))!.arrayBuffer());

    const { keyId, spriteId, stub } = newSprite('key_import');
    const imported = await stub.importFile(keyId, spriteId, bytes, { filename: 'dir/walk.cycle.aseprite' });
    expect(imported.summary).toMatchObject({ width: 6, height: 5 });
    expect(imported.warnings).toEqual([]);
    const [entry] = await keyIndex(keyId).list();
    expect(entry).toMatchObject({ sprite_id: spriteId, name: 'walk.cycle', width: 6, height: 5, frames: 1, layers: 1 });

    const palette = new TextEncoder().encode('ff0000\n00ff00\n0000ff\n');
    const out = await stub.applyPaletteFile(palette, 'hex');
    expect(out.result.summary.palette_size).toBe(3);
    expect((await stub.history()).labels).toEqual(['import palette']);
    expect((await stub.undo()).undone).toBe(true);
  });

  it('read_includes_history_on_request', async () => {
    const { keyId, spriteId, stub } = newSprite();
    await stub.create(keyId, spriteId, { width: 4, height: 4 });
    expect((await stub.read({ include: ['history'] })).history).toEqual({ labels: [], cursor: 0, can_undo: false, can_redo: false });
    await stub.apply([addLayer('a')], 'first');
    await stub.apply([addLayer('b'), addLayer('c')]);
    await stub.undo();
    const read = await stub.read({ include: ['structure', 'history'] });
    expect(read.summary?.layers.map((l) => l.name)).toEqual(['Layer 1', 'a']);
    expect(read.history).toEqual({ labels: ['first', 'add_layer + 1 more'], cursor: 1, can_undo: true, can_redo: true });
    // Only when asked for.
    expect((await stub.read({ include: ['structure'] })).history).toBeUndefined();
    expect((await stub.read()).history).toBeUndefined();
    // Survives eviction, like the history itself.
    await evictDurableObject(stub);
    expect((await stub.read({ include: ['history'] })).history).toEqual(read.history);
  });

  it('sprite_deleted_during_export_is_sprite_not_found', async () => {
    const { keyId, spriteId, stub } = newSprite();
    await stub.create(keyId, spriteId, { width: 4, height: 4 });
    await stub.apply([{ op: 'add_frame' }]);
    // Delete the sprite from inside the first R2 write, as a concurrent destroy would.
    const err = await runInDurableObject(stub, async (instance: SpriteSession) => {
      const target = instance as unknown as { env: Env };
      const files = target.env.FILES;
      target.env = { ...target.env, FILES: new Proxy(files, {
        get(r2, prop) {
          if (prop === 'put') return async (...args: Parameters<R2Bucket['put']>) => {
            await instance.destroy();
            return r2.put(...args);
          };
          const value = Reflect.get(r2, prop) as unknown;
          return typeof value === 'function' ? value.bind(r2) : value;
        },
      }) };
      try {
        return await rejection(instance.exportFiles({ format: 'png' }));
      } finally {
        target.env = { ...target.env, FILES: files };
      }
    });
    expect(err.code).toBe('sprite_not_found');
    expect((await env.FILES.list({ prefix: `exports/${keyId}/${spriteId}/` })).objects).toHaveLength(0);
  });

  it('imported_nan_float_property_is_zeroed_and_survives_eviction', async () => {
    // An .aseprite file whose float property is NaN. JSON has no NaN, so before decode replaced it
    // the stored project held null there and the sprite failed to load after eviction.
    const source = newSprite();
    await source.stub.create(source.keyId, source.spriteId, { width: 4, height: 4 });
    await source.stub.apply([{ op: 'set_user_data', object: { kind: 'sprite' }, properties: { ratio: 1.5 } }]);
    const [file] = await source.stub.exportFiles({ format: 'aseprite' });
    const bytes = new Uint8Array(await (await env.FILES.get(file!.path))!.arrayBuffer());
    const view = new DataView(bytes.buffer);
    let at = -1;
    for (let i = 0; i + 8 <= bytes.length; i++) {
      if (view.getFloat64(i, true) === 1.5) {
        at = i;
        break;
      }
    }
    expect(at).toBeGreaterThan(0);
    view.setFloat64(at, Number.NaN, true);

    const { keyId, spriteId, stub } = newSprite();
    const imported = await stub.importFile(keyId, spriteId, bytes, { filename: 'nan.aseprite' });
    expect(imported.warnings).toEqual(['1 float user data property was NaN or infinite and set to 0']);
    await evictDurableObject(stub);
    expect((await stub.summary()).width).toBe(4);
    await stub.apply([addLayer('after')]);
    expect((await stub.summary()).layers.map((l) => l.name)).toContain('after');
  });

  it('create_refuses_a_sprite_whose_saved_form_does_not_load', async () => {
    // Stands in for any document the engine can save but not load back: nothing may be stored.
    const load = WasmSession.load;
    WasmSession.load = () => {
      throw JSON.stringify({ code: 'decode_failed', message: 'Codec error (spritestudio): Invalid project JSON: invalid type: null, expected f64' });
    };
    const { keyId, spriteId, stub } = newSprite('key_unloadable');
    let err: EngineError;
    try {
      err = await rejection(stub.create(keyId, spriteId, { width: 4, height: 4 }));
    } finally {
      WasmSession.load = load;
    }
    expect(err.code).toBe('decode_failed');
    expect(err.message).toContain('does not load again');
    expect((await rejection(stub.summary())).code).toBe('sprite_not_found');
    expect(await keyIndex(keyId).list()).toEqual([]);
    // The id stays free: a later create with a working engine succeeds.
    expect((await stub.create(keyId, spriteId, { width: 4, height: 4 })).width).toBe(4);
  });

  it('apply_with_bad_preview_keeps_the_edit_and_reports_the_preview_error', async () => {
    const { keyId, spriteId, stub } = newSprite();
    await stub.create(keyId, spriteId, { width: 4, height: 4 });
    const out = await stub.apply([addLayer('kept')], 'keep', { layout: 'single', frames: 'all', scale: 99 });
    expect(out.preview).toBeUndefined();
    expect(out.preview_error?.code).toBe('invalid_input');
    expect((await stub.history()).labels).toEqual(['keep']);
  });

  it('revision_mismatch_refuses_to_revert', async () => {
    const { keyId, spriteId, stub } = newSprite();
    await stub.create(keyId, spriteId, { width: 4, height: 4 });
    await stub.apply([addLayer('a')], 'A');
    const revision = Number(await metaValue(stub, 'revision'));
    expect(revision).toBeGreaterThan(0);
    const before = await storedDoc(stub);

    const errors = vi.spyOn(console, 'error').mockImplementation(() => {});
    try {
      await runInDurableObject(stub, (_i, state) => {
        state.storage.sql.exec("UPDATE meta SET value = ? WHERE key = 'revision'", String(revision + 7));
      });
      expect((await rejection(stub.undo())).code).toBe('internal');
      expect(await storedDoc(stub)).toEqual(before);
      expect((await stub.history()).cursor).toBe(1);
    } finally {
      errors.mockRestore();
    }
  });

  it('wasm_trap_aborts_the_object_and_the_next_call_reloads', async () => {
    const { keyId, spriteId, stub } = newSprite();
    await stub.create(keyId, spriteId, { width: 4, height: 4 });
    await stub.apply([addLayer('a')], 'A');
    const before = await storedDoc(stub);

    await runInDurableObject(stub, async (instance, state) => {
      const internals = instance as unknown as { session: { free(): void } | null };
      await instance.summary();
      internals.session?.free();
      let freed = 0;
      internals.session = {
        apply: () => {
          throw new WebAssembly.RuntimeError('unreachable');
        },
        free: () => {
          freed += 1;
        },
      } as never;
      const abort = vi.spyOn(state, 'abort').mockImplementation(() => {});
      const errors = vi.spyOn(console, 'error').mockImplementation(() => {});
      try {
        const err = await rejection(instance.apply([addLayer('b')], 'B'));
        expect(err.code).toBe('internal');
        expect(err.trapped).toBe(true);
        expect(abort).toHaveBeenCalledTimes(1);
        expect(freed).toBe(1);
        expect(internals.session).toBeNull();
      } finally {
        abort.mockRestore();
        errors.mockRestore();
      }
      // The next call loads a fresh engine session from storage.
      expect((await instance.summary()).layers.map((l) => l.name)).toEqual(['Layer 1', 'a']);
    });
    expect(await storedDoc(stub)).toEqual(before);
    expect(await stub.history()).toEqual({ labels: ['A'], cursor: 1, can_undo: true, can_redo: false });
  });
});

describe('KeyIndex', () => {
  it('tracks create, edits, and removal', async () => {
    const keyId = `key_index_${Date.now()}`;
    const a = newSprite(keyId);
    const b = newSprite(keyId);
    await a.stub.create(keyId, a.spriteId, { width: 8, height: 4, name: 'first' });
    await b.stub.create(keyId, b.spriteId, { width: 2, height: 2 });

    let list = await keyIndex(keyId).list();
    expect(list.map((e) => e.sprite_id).sort()).toEqual([a.spriteId, b.spriteId].sort());
    const first = list.find((e) => e.sprite_id === a.spriteId)!;
    expect(first).toMatchObject({ name: 'first', width: 8, height: 4, frames: 1, layers: 1 });
    expect(Date.parse(first.created_at)).not.toBeNaN();

    await a.stub.apply([addLayer('x'), { op: 'add_frame' }]);
    list = await keyIndex(keyId).list();
    expect(list.find((e) => e.sprite_id === a.spriteId)).toMatchObject({ frames: 2, layers: 2 });

    await b.stub.destroy();
    list = await keyIndex(keyId).list();
    expect(list.map((e) => e.sprite_id)).toEqual([a.spriteId]);

    // Other keys see nothing.
    expect(await keyIndex(`${keyId}_other`).list()).toEqual([]);
  });

  it('touch on a missing entry does nothing', async () => {
    const index = keyIndex(`key_touch_${Date.now()}`);
    await runInDurableObject(index, async (instance: KeyIndex) => {
      expect(instance.touch('spr_missing', { width: 1, height: 1, frames: 1, layers: [] })).toBe(false);
      expect(instance.list()).toEqual([]);
    });
  });
});
