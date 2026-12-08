// One sprite. Each `SpriteSession` Durable Object (named `<key_id>:<sprite_id>`) runs the WASM
// engine on its sprite and keeps the document and its undo history in its own SQLite storage, so
// both survive eviction and restarts.
//
// Storage:
//   meta(key, value)       key_id, sprite_id, name, created_at, last_used_at (ms), revision, cursor,
//                          index_listed, index_touched_at (ms), index_counts
//   doc_chunks(seq, data)  the engine's save() bytes, split into 1 MB rows
//   history(seq, ...)      one row per undo step: label, undo and redo records, revisions
//   record_chunks(...)     records over 512 KiB, in 1 MB rows like the document
//
// Every mutating call reads state, runs the engine, and writes storage with no `await` in between,
// so concurrent requests cannot interleave inside it. The only awaits come after the state write
// (alarm and key index updates), inside `blockConcurrencyWhile` (deletion), or in exports, which
// write their files to R2 and change no state.

import { DurableObject } from 'cloudflare:workers';
import { EngineError, WasmSession, initEngine, parseEngineError, renderPreview, type RenderedPreview, type WasmRevertResult } from './engine';
import { ExportWriter, type StoredExportFile } from './files';
import type { IndexSummary, KeyIndex, SpriteListEntry } from './key-index';

/** Largest blob stored in one SQLite row. Durable Object rows may be at most 2 MB. */
export const CHUNK_BYTES = 1024 * 1024;
/**
 * Largest undo or redo record stored inline in its history row; larger ones go to `record_chunks`.
 * A quarter of the 2 MB row limit, so a row stays under it even if both records were inline at once.
 */
export const INLINE_RECORD_BYTES = 512 * 1024;
/** Reads refresh the sprite's key index entry at most this often. */
export const INDEX_TOUCH_MS = 60 * 60 * 1000;
/** Edits refresh the key index entry at most this often, unless they change what the list shows (size, frames, layers). */
export const INDEX_EDIT_TOUCH_MS = 60 * 1000;
/** The retention alarm is pushed back at most this often. It reschedules itself from `last_used_at` when it fires early, so it never needs to be exact. */
export const ALARM_REFRESH_MS = 24 * 60 * 60 * 1000;
/** Largest saved sprite `projectBytes` returns, kept under the Workers RPC message limit. */
export const MAX_PROJECT_COPY_BYTES = 24 * 1024 * 1024;
/** Undo steps kept per sprite; the oldest are dropped first. */
export const HISTORY_LIMIT = 100;
/** A sprite is deleted this long after its last use. */
export const RETENTION_MS = 30 * 24 * 60 * 60 * 1000;

export type JsonValue = string | number | boolean | null | JsonValue[] | { [key: string]: JsonValue };
export type JsonObject = { [key: string]: JsonValue };

/** One engine operation, such as `{ "op": "add_layer", "name": "ink" }`. See `schema/engine.schema.json` (`Op`). */
export type Op = { op: string } & JsonObject;
/** `CreateSpec` from the engine schema. */
export type CreateSpec = { width: number; height: number; name?: string } & JsonObject;
/** `ImportSpec` from the engine schema. */
export type ImportSpec = { filename?: string; format?: JsonValue } & JsonObject;
/** `PreviewOptions` from the engine schema. */
export type PreviewOptions = JsonObject;
/** `ReadRequest` from the engine schema. */
export type ReadRequest = JsonObject;
/** `ExportOptions` from the engine schema. */
export type ExportOptions = { format: string } & JsonObject;
/** `PasteSpec` from the engine schema: where a pasted layer goes. */
export type PasteSpec = { name?: string; frame?: number; x?: number; y?: number };
/** Palette file formats `applyPaletteFile` accepts. */
export type PaletteFileFormat = 'gpl' | 'pal' | 'hex';

export interface LayerSummary {
  id: number;
  name: string;
  kind: string;
  visible: boolean;
  locked: boolean;
  opacity: number;
  blend_mode: string;
  parent?: number;
}

export interface TagSummary {
  name: string;
  from: number;
  to: number;
  direction: string;
}

/** `SpriteSummary` from the engine schema. */
export interface SpriteSummary {
  width: number;
  height: number;
  color_mode: string;
  frames: number;
  layers: LayerSummary[];
  tags: TagSummary[];
  palette_size: number;
  /** Palette colors by index, as hex. */
  palette: string[];
  /** Whether drawing is snapped to the palette. */
  palette_lock: boolean;
  transparent_index?: number;
  cel_bytes: number;
  selection?: { x: number; y: number; width: number; height: number; pixels: number };
}

/** `CreatedRef` from the engine schema: a layer, frame, tag, slice, or palette entries a batch made. */
export interface CreatedRef {
  kind: string;
  id?: number;
  name?: string;
  tileset_id?: number | null;
  index?: number;
  first?: number;
  count?: number;
}

/** `CelChange` from the engine schema: one cel a batch changed. */
export interface CelChange {
  layer: number;
  layer_name: string;
  frame: number;
  pixels_changed: number;
  /** `[x, y, w, h]` of the changed pixels. */
  bounds?: [number, number, number, number];
}

/** `EditReport` from the engine schema: what a batch did to the pixels. */
export interface EditReport {
  changes: CelChange[];
  more_changes?: number;
  colors: number;
  off_palette?: string[];
  off_palette_count?: number;
  snapped_pixels?: number;
  notes?: string[];
}

/** `LintReport` from the engine schema: checks of the sprite as it renders. */
export interface LintReport {
  frames_checked: number;
  colors: number;
  off_palette: string[];
  off_palette_count: number;
  near_duplicate_colors: [string, string][];
  isolated_pixels: { frame: number; x: number; y: number }[];
  isolated_pixel_count: number;
  partial_alpha_pixels: number;
  edge_bumps?: { frame: number; x: number; y: number }[];
  edge_bump_count?: number;
  banding?: { frame: number; x: number; y: number }[];
  banding_count?: number;
  notes: string[];
}

/** `ApplyResult` from the engine schema. */
export interface ApplyResult {
  applied: number;
  summary: SpriteSummary;
  created: CreatedRef[];
  report: EditReport;
  palette_changed: boolean;
}

/** The wire form of an `EngineError` (`EngineError.toJSON()`). */
export interface EngineErrorJson {
  code: string;
  message: string;
  op_index?: number;
  details?: object;
}

/** `ReadResult` from the engine schema. */
export interface ReadResult {
  summary?: SpriteSummary | null;
  palette?: string[] | null;
  transparent_index?: number | null;
  pixels?: {
    x: number;
    y: number;
    w: number;
    h: number;
    rows?: string[];
    hex_rows?: string[][];
    legend?: Record<string, string>;
  } | null;
  /** With `include: ["lint"]`: the engine's `LintReport`. */
  lint?: LintReport | null;
  /** With `include: ["history"]`: the stored undo steps. */
  history?: HistoryListing | null;
}

/** Result of `apply` and `applyPaletteFile`. */
export interface ApplyOutcome {
  result: ApplyResult;
  /** The rendered preview, when preview options were given and rendering succeeded. */
  preview?: RenderedPreview;
  /** Why the preview failed. The edit itself was applied and saved. */
  preview_error?: EngineErrorJson;
  /** After a paste: data from the source file that could not be kept. */
  warnings?: string[];
}

/** Result of `render`: the preview and the sprite's summary, so callers need no second call. */
export interface RenderOutcome extends RenderedPreview {
  summary: SpriteSummary;
}

/** Result of `undo` and `redo`. `undone` is true when a step was undone (or redone). */
export interface UndoOutcome {
  undone: boolean;
  reason?: 'history_empty' | 'nothing_to_redo';
  /** The label of the step undone or redone. */
  label?: string;
  summary: SpriteSummary;
}

/** `HistoryListing` from the engine schema: labels of the stored steps, oldest first. The first `cursor` can be undone; the rest redone. */
export interface HistoryListing {
  labels: string[];
  cursor: number;
  can_undo: boolean;
  can_redo: boolean;
}

type RecordKind = 'undo' | 'redo';

interface HistoryRow extends Record<string, SqlStorageValue> {
  seq: number;
  label: string;
  after_revision: number;
  redo_revision: number | null;
  undo_parts: number;
  redo_parts: number;
  has_undo: number;
  has_redo: number;
}

export class SpriteSession extends DurableObject<Env> {
  private readonly sql: SqlStorage;
  /** The engine's copy of the sprite, loaded lazily from storage. At most one per object. */
  private session: WasmSession | null = null;

  constructor(ctx: DurableObjectState, env: Env) {
    super(ctx, env);
    this.sql = ctx.storage.sql;
  }

  // ---- RPC methods -----------------------------------------------------------------------

  /** Creates the sprite. Fails with `invalid_input` when this object already holds one. */
  async create(keyId: string, spriteId: string, spec: CreateSpec): Promise<SpriteSummary> {
    await this.refuseExisting();
    initEngine();
    const session = this.engine(() => WasmSession.create(JSON.stringify(spec)));
    const summary = this.start(keyId, spriteId, spec.name ?? 'Sprite', session);
    await this.afterCreate(summary);
    return summary;
  }

  /** Creates the sprite from an `.aseprite`, PNG, GIF, or sprite sheet file. */
  async importFile(keyId: string, spriteId: string, bytes: Uint8Array, spec: ImportSpec): Promise<{ summary: SpriteSummary; warnings: string[] }> {
    await this.refuseExisting();
    initEngine();
    const imported = this.engine(() => WasmSession.import(bytes, JSON.stringify(spec)));
    const warnings = JSON.parse(imported.warnings_json) as string[];
    const summary = this.start(keyId, spriteId, importName(spec.filename ?? ''), imported.session);
    await this.afterCreate(summary);
    return { summary, warnings };
  }

  /**
   * Applies a batch of operations atomically as one undo step. With `preview`, also renders the
   * result. Without `label`, the step is labeled like the engine does (`add_layer + 2 more`).
   */
  async apply(ops: Op[], label?: string, preview?: PreviewOptions): Promise<ApplyOutcome> {
    const session = this.loadSession();
    const out = this.engine(() => session.apply(JSON.stringify(ops), label ?? null));
    return this.finishEdit(session, label ?? defaultLabel(ops), out.result_json, out.undo_record, preview);
  }

  /** Replaces the palette with a palette file's colors as one undo step. */
  async applyPaletteFile(bytes: Uint8Array, format: PaletteFileFormat, preview?: PreviewOptions): Promise<ApplyOutcome> {
    const session = this.loadSession();
    const out = this.engine(() => session.apply_palette_file(bytes, format));
    return this.finishEdit(session, 'import palette', out.result_json, out.undo_record, preview);
  }

  /**
   * Pastes another sprite into this one as a new top layer, as one undo step. `bytes` is a file to import with `spec`, or with `spec` null a saved project (from `projectBytes`).
   */
  async paste(bytes: Uint8Array, spec: ImportSpec | null, place: PasteSpec, preview?: PreviewOptions): Promise<ApplyOutcome> {
    const session = this.loadSession();
    const out = this.engine(() => session.paste(bytes, spec ? JSON.stringify(spec) : undefined, JSON.stringify(place)));
    const outcome = await this.finishEdit(session, 'paste layer', out.result_json, out.undo_record, preview);
    outcome.warnings = JSON.parse(out.warnings_json) as string[];
    return outcome;
  }

  /** The sprite's saved project, for pasting into another sprite. Fails with `limit_exceeded` over `MAX_PROJECT_COPY_BYTES`. */
  async projectBytes(): Promise<Uint8Array> {
    this.requireSprite();
    const size = this.sql.exec<{ n: number }>('SELECT COALESCE(SUM(LENGTH(data)), 0) AS n FROM doc_chunks').one().n;
    if (size > MAX_PROJECT_COPY_BYTES) {
      throw new EngineError('limit_exceeded', `The source sprite is ${size} bytes saved, over the ${MAX_PROJECT_COPY_BYTES} byte limit for copying between sprites. Export it as "aseprite" and import that file with sprite_id instead.`, undefined, {
        what: 'sprite copy size',
        limit: MAX_PROJECT_COPY_BYTES,
        requested: size,
      });
    }
    const bytes = this.readBlobRows(this.sql.exec<{ data: ArrayBuffer }>('SELECT data FROM doc_chunks ORDER BY seq'));
    return this.afterRead(bytes);
  }

  /** Undoes the newest step that has not been undone. */
  async undo(): Promise<UndoOutcome> {
    const session = this.loadSession();
    const cursor = this.cursor();
    const row = this.historyRow(cursor);
    if (!row || !row.has_undo) {
      return this.afterRead({ undone: false, reason: 'history_empty', summary: this.summaryOf(session) });
    }
    const revision = this.revision();
    this.checkRevision(row.after_revision, revision, 'undo', row.seq);
    const out = this.revert(session, row.seq, 'undo');
    const next = revision + 1;
    this.persist(session, () => {
      // Clear first so the row never holds both records (see INLINE_RECORD_BYTES).
      this.clearRecord(row.seq, 'undo');
      this.writeRecord(row.seq, 'redo', out.inverse_record);
      this.sql.exec('UPDATE history SET redo_revision = ? WHERE seq = ?', next, row.seq);
      // The step below is now the newest, and the document is the one its record came from.
      this.sql.exec('UPDATE history SET after_revision = ? WHERE seq = ?', next, row.seq - 1);
      this.setMeta('cursor', row.seq - 1);
      this.setMeta('revision', next);
    });
    const summary = JSON.parse(out.summary_json) as SpriteSummary;
    await this.afterEdit(summary);
    return { undone: true, label: row.label, summary };
  }

  /** Redoes the oldest undone step. A new edit after an undo discards the steps that could be redone. */
  async redo(): Promise<UndoOutcome> {
    const session = this.loadSession();
    const cursor = this.cursor();
    const row = this.historyRow(cursor + 1);
    if (!row || !row.has_redo) {
      return this.afterRead({ undone: false, reason: 'nothing_to_redo', summary: this.summaryOf(session) });
    }
    const revision = this.revision();
    this.checkRevision(row.redo_revision, revision, 'redo', row.seq);
    const out = this.revert(session, row.seq, 'redo');
    const next = revision + 1;
    this.persist(session, () => {
      this.clearRecord(row.seq, 'redo');
      this.writeRecord(row.seq, 'undo', out.inverse_record);
      this.sql.exec('UPDATE history SET after_revision = ?, redo_revision = NULL WHERE seq = ?', next, row.seq);
      // The next step to redo was recorded against the document as it is now.
      this.sql.exec('UPDATE history SET redo_revision = ? WHERE seq = ?', next, row.seq + 1);
      this.setMeta('cursor', row.seq);
      this.setMeta('revision', next);
    });
    const summary = JSON.parse(out.summary_json) as SpriteSummary;
    await this.afterEdit(summary);
    return { undone: true, label: row.label, summary };
  }

  /** The stored steps. `labels.slice(0, cursor)` can be undone, newest last; the rest redone. */
  async history(): Promise<HistoryListing> {
    this.requireSprite();
    return this.afterRead(this.historyListing());
  }

  /** Renders a PNG preview (`PreviewOptions`), with the sprite's summary. */
  async render(opts: PreviewOptions = {}): Promise<RenderOutcome> {
    const session = this.loadSession();
    const preview = this.engine(() => renderPreview(session, opts));
    return this.afterRead({ ...preview, summary: this.summaryOf(session) });
  }

  /** Reads structure, palette, pixels, or undo history (`ReadRequest`). The engine reads the sprite; the history comes from storage. */
  async read(req: ReadRequest = {}): Promise<ReadResult> {
    const session = this.loadSession();
    const result = JSON.parse(this.engine(() => session.read(JSON.stringify(req)))) as ReadResult;
    // The engine has validated `include` by now, so it is an array of known part names.
    if (Array.isArray(req.include) && req.include.includes('history')) result.history = this.historyListing();
    return this.afterRead(result);
  }

  /**
   * Exports (`ExportOptions`) straight to R2 and returns only the stored files' metadata; the Worker signs their URLs. Files are made and stored one at a time (a large SVG in pieces), so at most one file's bytes are held beside the document, and none cross RPC. On failure the files stored so far are deleted.
   */
  async exportFiles(opts: ExportOptions): Promise<StoredExportFile[]> {
    const session = this.loadSession();
    const job = this.engine(() => session.export_job(JSON.stringify(opts)));
    const spriteId = this.meta('sprite_id')!;
    const writer = new ExportWriter(this.env, this.meta('key_id')!, spriteId);
    try {
      // The job holds its own view of the sprite, so edits made while a file uploads do not change it.
      for (let file = this.engine(() => job.next()); file; file = this.engine(() => job.next())) {
        const bytes = file.bytes;
        // A file without bytes (a large SVG) is made piece by piece while it streams to R2.
        if (bytes) await writer.put({ name: file.name, mime: file.mime, bytes });
        else await writer.putPieces(file, () => this.engine(() => job.piece()));
      }
    } catch (e) {
      await writer.discard();
      throw e instanceof EngineError ? e : parseEngineError(e);
    } finally {
      try {
        job.free();
      } catch (e) {
        console.error(JSON.stringify({ event: 'export_free_failed', message: String(e) }));
      }
    }
    // A destroy or expiry may have run while files uploaded; the sprite is gone, so say so.
    if (!this.hasSprite() || this.meta('sprite_id') !== spriteId) {
      await writer.discard();
      this.requireSprite();
      throw new EngineError('sprite_not_found', 'The sprite was deleted while it was being exported.');
    }
    return this.afterRead(writer.stored);
  }

  /** The sprite's summary. */
  async summary(): Promise<SpriteSummary> {
    const session = this.loadSession();
    return this.afterRead(this.summaryOf(session));
  }

  /** Deletes the sprite, its history, and its key index entry. Fails with `sprite_not_found` if there is none. */
  async destroy(): Promise<void> {
    this.requireSprite();
    const keyId = this.meta('key_id')!;
    const spriteId = this.meta('sprite_id')!;
    // Unlist first: if deletion then fails, the sprite is unlisted but still expires by alarm.
    await this.keyIndex(keyId).remove(spriteId);
    await this.deleteEverything();
  }

  /** Retention: deletes the sprite once it has been idle for `RETENTION_MS`, else reschedules. */
  override async alarm(): Promise<void> {
    if (!this.hasSprite()) return;
    const due = Number(this.meta('last_used_at') ?? 0) + RETENTION_MS;
    if (Date.now() < due) {
      await this.ctx.storage.setAlarm(due);
      return;
    }
    const keyId = this.meta('key_id')!;
    const spriteId = this.meta('sprite_id')!;
    console.log(JSON.stringify({ event: 'sprite_expired', key_id: keyId, sprite_id: spriteId }));
    await this.keyIndex(keyId).remove(spriteId);
    await this.deleteEverything();
  }

  // ---- Lifecycle helpers ---------------------------------------------------------------------

  /** Fails with `invalid_input` when this object holds a sprite, first relisting it if it is unlisted. */
  private async refuseExisting(): Promise<void> {
    if (!this.hasSprite()) return;
    await this.syncIndex(null, false);
    throw new EngineError('invalid_input', 'A sprite with this id already exists');
  }

  /**
   * Stores a new sprite's first document. Synchronous, like every state write. The engine session
   * is freed and the saved bytes are loaded back to become the live session, so a sprite whose saved
   * form would not load (and so would be lost on the next eviction) is refused with `decode_failed`
   * and never stored. Only one copy of the document is in engine memory at a time.
   */
  private start(keyId: string, spriteId: string, name: string, session: WasmSession): SpriteSummary {
    let summary: SpriteSummary;
    let chunks: Uint8Array[];
    try {
      summary = this.summaryOf(session);
      chunks = this.engine(() => session.save_chunks());
    } finally {
      try {
        session.free();
      } catch (e) {
        console.error(JSON.stringify({ event: 'session_free_failed', message: String(e) }));
      }
    }
    let loaded: WasmSession;
    try {
      loaded = this.engine(() => WasmSession.load(joinBytes(chunks)));
    } catch (e) {
      const err = parseEngineError(e);
      if (err.code === 'internal') throw err;
      console.error(JSON.stringify({ event: 'saved_sprite_unloadable', sprite_id: spriteId, error: err.toJSON() }));
      throw new EngineError('decode_failed', `The sprite could not be stored: its saved form does not load again (${err.message}). Nothing was created.`);
    }
    const now = Date.now();
    try {
      this.ctx.storage.transactionSync(() => {
        this.createTables();
        this.setMeta('key_id', keyId);
        this.setMeta('sprite_id', spriteId);
        this.setMeta('name', name);
        this.setMeta('created_at', now);
        this.setMeta('last_used_at', now);
        this.setMeta('revision', 0);
        this.setMeta('cursor', 0);
        this.writeDoc(chunks);
      });
    } catch (e) {
      loaded.free();
      throw parseEngineError(e);
    }
    this.replaceSession(loaded);
    return summary;
  }

  private async afterCreate(summary: SpriteSummary): Promise<void> {
    await this.refreshAlarm(true);
    await this.syncIndex(summary, true);
  }

  /** Pushes the retention alarm back when it is missing or more than `ALARM_REFRESH_MS` behind (or `force` is set). An alarm that fires early reschedules itself from `last_used_at`, so leaving it a day behind loses nothing and saves a storage write on every call. */
  private async refreshAlarm(force = false): Promise<void> {
    const due = Date.now() + RETENTION_MS;
    if (!force) {
      const current = await this.ctx.storage.getAlarm();
      if (current !== null && due - current < ALARM_REFRESH_MS) return;
    }
    await this.ctx.storage.setAlarm(due);
  }

  /** Stores an applied edit as a new undo step and optionally renders a preview. */
  private async finishEdit(session: WasmSession, label: string, resultJson: string, undoRecord: Uint8Array, preview?: PreviewOptions): Promise<ApplyOutcome> {
    const result = JSON.parse(resultJson) as ApplyResult;
    const cursor = this.cursor();
    const next = this.revision() + 1;
    const seq = cursor + 1;
    this.persist(session, () => {
      // A new edit discards every step that could have been redone.
      this.sql.exec('DELETE FROM history WHERE seq > ?', cursor);
      this.sql.exec('DELETE FROM record_chunks WHERE seq > ?', cursor);
      this.sql.exec(
        'INSERT INTO history (seq, label, undo, undo_parts, redo, redo_parts, after_revision, redo_revision) VALUES (?, ?, NULL, 0, NULL, 0, ?, NULL)',
        seq,
        label,
        next,
      );
      this.writeRecord(seq, 'undo', undoRecord);
      this.sql.exec('DELETE FROM history WHERE seq <= ?', seq - HISTORY_LIMIT);
      this.sql.exec('DELETE FROM record_chunks WHERE seq <= ?', seq - HISTORY_LIMIT);
      this.setMeta('cursor', seq);
      this.setMeta('revision', next);
    });
    const outcome: ApplyOutcome = { result };
    if (preview) {
      try {
        outcome.preview = this.engine(() => renderPreview(session, preview));
      } catch (e) {
        outcome.preview_error = parseEngineError(e).toJSON() as EngineErrorJson;
      }
    }
    await this.afterEdit(result.summary);
    return outcome;
  }

  /**
   * Saves the engine's document and runs `write` in the same transaction, also stamping the last
   * use. If anything fails, the in-memory session no longer matches storage, so it is dropped and
   * the next call reloads.
   */
  private persist(session: WasmSession, write: () => void): void {
    try {
      const chunks = this.engine(() => session.save_chunks());
      this.ctx.storage.transactionSync(() => {
        this.writeDoc(chunks);
        write();
        this.setMeta('last_used_at', Date.now());
      });
    } catch (e) {
      this.dropSession();
      throw e instanceof EngineError ? e : parseEngineError(e);
    }
  }

  /** After a read: stamps the last use, pushes the retention alarm back, and refreshes the index hourly. */
  private async afterRead<T>(value: T): Promise<T> {
    this.setMeta('last_used_at', Date.now());
    await this.refreshAlarm();
    await this.syncIndex(null, false);
    return value;
  }

  /**
   * After an edit (already stamped in its transaction): retention alarm and key index. The index is updated at once when the edit changed what the list shows (size, frames, layers), else at most once per `INDEX_EDIT_TOUCH_MS`, so a run of drawing batches does not pay a second Durable Object call each.
   */
  private async afterEdit(summary: IndexSummary): Promise<void> {
    await this.refreshAlarm();
    const counts = indexCounts(summary);
    const changed = this.meta('index_counts') !== counts;
    const stale = Date.now() - Number(this.meta('index_touched_at') ?? 0) >= INDEX_EDIT_TOUCH_MS;
    await this.syncIndex(summary, changed || stale);
  }

  /**
   * Brings this sprite's `KeyIndex` entry up to date: adds it when it is not listed (a failed add
   * at create, or an entry removed elsewhere), else touches it when `force` is set or the last
   * touch is over `INDEX_TOUCH_MS` old. Failures are logged and retried by a later call, because
   * the sprite itself is saved and a stale list entry is not worth failing a call over.
   */
  private async syncIndex(summary: IndexSummary | null, force: boolean): Promise<void> {
    const keyId = this.meta('key_id');
    const spriteId = this.meta('sprite_id');
    if (!keyId || !spriteId) return;
    const listed = this.meta('index_listed') === '1';
    const now = Date.now();
    if (listed && !force && now - Number(this.meta('index_touched_at') ?? 0) < INDEX_TOUCH_MS) return;
    try {
      const current = summary ?? this.summaryOf(this.loadSession());
      const counts: IndexSummary = { width: current.width, height: current.height, frames: current.frames, layers: current.layers };
      const index = this.keyIndex(keyId);
      const touched = listed && (await index.touch(spriteId, counts));
      if (!touched) await index.add(this.listEntry(spriteId, counts));
      // A destroy or expiry may have run during the awaits; do not leave its entry behind.
      if (!this.hasSprite() || this.meta('sprite_id') !== spriteId) {
        await index.remove(spriteId);
        return;
      }
      this.setMeta('index_listed', 1);
      this.setMeta('index_touched_at', now);
      this.setMeta('index_counts', indexCounts(counts));
    } catch (e) {
      console.error(JSON.stringify({ event: 'key_index_sync_failed', sprite_id: spriteId, message: String(e) }));
    }
  }

  private listEntry(spriteId: string, summary: IndexSummary): SpriteListEntry {
    return {
      sprite_id: spriteId,
      name: this.meta('name') ?? '',
      width: summary.width,
      height: summary.height,
      frames: summary.frames,
      layers: summary.layers.length,
      created_at: new Date(Number(this.meta('created_at'))).toISOString(),
      last_used_at: new Date(Number(this.meta('last_used_at'))).toISOString(),
    };
  }

  private async deleteEverything(): Promise<void> {
    await this.ctx.blockConcurrencyWhile(async () => {
      this.dropSession();
      await this.ctx.storage.deleteAlarm();
      await this.ctx.storage.deleteAll();
    });
  }

  private keyIndex(keyId: string): DurableObjectStub<KeyIndex> {
    return this.env.KEY_INDEX.get(this.env.KEY_INDEX.idFromName(keyId));
  }

  // ---- Engine session ------------------------------------------------------------------------

  /** The engine session, loaded from storage on first use after eviction. */
  private loadSession(): WasmSession {
    this.requireSprite();
    if (this.session) return this.session;
    initEngine();
    const bytes = this.readBlobRows(this.sql.exec<{ data: ArrayBuffer }>('SELECT data FROM doc_chunks ORDER BY seq'));
    if (bytes.length === 0) {
      console.error(JSON.stringify({ event: 'document_missing', sprite_id: this.meta('sprite_id') }));
      throw new EngineError('internal', 'The stored sprite document is missing');
    }
    this.session = this.engine(() => WasmSession.load(bytes));
    return this.session;
  }

  private replaceSession(session: WasmSession): void {
    if (this.session && this.session !== session) this.dropSession();
    this.session = session;
  }

  private dropSession(): void {
    const session = this.session;
    this.session = null;
    if (!session) return;
    try {
      session.free();
    } catch (e) {
      console.error(JSON.stringify({ event: 'session_free_failed', message: String(e) }));
    }
  }

  /**
   * Runs an engine call and converts what it throws into an `EngineError`. A trap means the WASM
   * instance may hold corrupted memory, so the session is dropped and the object is aborted: the
   * isolate restarts and the next call loads the sprite from storage.
   */
  private engine<T>(fn: () => T): T {
    try {
      return fn();
    } catch (e) {
      const err = parseEngineError(e);
      if (err.trapped) {
        console.error(JSON.stringify({ event: 'engine_trap', sprite_id: this.safeMeta('sprite_id'), message: err.message }));
        this.dropSession();
        // In production `abort` throws and resets the object, so nothing after it runs here, and
        // the caller sees a generic reset error rather than this EngineError. Callers must pass
        // every stub failure through `parseEngineError`, which maps unknown errors to `internal`.
        this.ctx.abort('The sprite engine trapped; restarting');
      }
      throw err;
    }
  }

  private summaryOf(session: WasmSession): SpriteSummary {
    return JSON.parse(this.engine(() => session.summary())) as SpriteSummary;
  }

  // ---- Storage -------------------------------------------------------------------------------

  private createTables(): void {
    this.sql.exec(`
      CREATE TABLE IF NOT EXISTS meta (key TEXT PRIMARY KEY, value TEXT);
      CREATE TABLE IF NOT EXISTS doc_chunks (seq INTEGER PRIMARY KEY, data BLOB);
      CREATE TABLE IF NOT EXISTS history (
        seq INTEGER PRIMARY KEY,
        label TEXT NOT NULL,
        undo BLOB,
        undo_parts INTEGER NOT NULL DEFAULT 0,
        redo BLOB,
        redo_parts INTEGER NOT NULL DEFAULT 0,
        after_revision INTEGER NOT NULL,
        redo_revision INTEGER
      );
      CREATE TABLE IF NOT EXISTS record_chunks (
        seq INTEGER NOT NULL,
        kind TEXT NOT NULL,
        part INTEGER NOT NULL,
        data BLOB NOT NULL,
        PRIMARY KEY (seq, kind, part)
      );
    `);
  }

  private hasSprite(): boolean {
    const table = this.sql.exec("SELECT 1 FROM sqlite_master WHERE type = 'table' AND name = 'meta'").toArray();
    return table.length > 0 && this.meta('sprite_id') !== undefined;
  }

  private requireSprite(): void {
    if (!this.hasSprite()) {
      this.dropSession();
      throw new EngineError('sprite_not_found', 'No sprite with this id. It may have been deleted or expired after 30 days without use; list_sprites shows the sprites that exist.');
    }
  }

  private meta(key: string): string | undefined {
    const rows = this.sql.exec<{ value: string }>('SELECT value FROM meta WHERE key = ?', key).toArray();
    return rows[0]?.value;
  }

  private safeMeta(key: string): string | undefined {
    try {
      return this.meta(key);
    } catch {
      return undefined;
    }
  }

  private setMeta(key: string, value: string | number): void {
    this.sql.exec('INSERT OR REPLACE INTO meta (key, value) VALUES (?, ?)', key, String(value));
  }

  private cursor(): number {
    return Number(this.meta('cursor') ?? 0);
  }

  private revision(): number {
    return Number(this.meta('revision') ?? 0);
  }

  private historyListing(): HistoryListing {
    const cursor = this.cursor();
    const rows = this.sql.exec<{ seq: number; label: string }>('SELECT seq, label FROM history ORDER BY seq').toArray();
    return {
      labels: rows.map((r) => r.label),
      cursor: rows.filter((r) => r.seq <= cursor).length,
      can_undo: Boolean(this.historyRow(cursor)?.has_undo),
      can_redo: Boolean(this.historyRow(cursor + 1)?.has_redo),
    };
  }

  private historyRow(seq: number): HistoryRow | undefined {
    return this.sql
      .exec<HistoryRow>(
        `SELECT seq, label, after_revision, redo_revision, undo_parts, redo_parts,
           (undo IS NOT NULL OR undo_parts > 0) AS has_undo, (redo IS NOT NULL OR redo_parts > 0) AS has_redo
         FROM history WHERE seq = ?`,
        seq,
      )
      .toArray()[0];
  }

  /** Refuses to revert a record against any document but the one it was made from. */
  private checkRevision(expected: number | null, actual: number, action: RecordKind, seq: number): void {
    if (expected === actual) return;
    console.error(JSON.stringify({ event: 'history_revision_mismatch', sprite_id: this.meta('sprite_id'), action, seq, expected, actual }));
    throw new EngineError('internal', `The ${action} history does not match the current sprite, so nothing was changed`);
  }

  /**
   * Reverts a stored record. The engine leaves the sprite unchanged when it refuses a record, but
   * that refusal means stored history is wrong, not that the caller erred, so it is `internal`.
   */
  private revert(session: WasmSession, seq: number, kind: RecordKind): WasmRevertResult {
    const record = this.readRecord(seq, kind);
    try {
      return this.engine(() => session.revert(record));
    } catch (e) {
      const err = parseEngineError(e);
      if (err.code === 'internal') throw err;
      console.error(JSON.stringify({ event: 'history_record_refused', sprite_id: this.meta('sprite_id'), action: kind, seq, error: err.toJSON() }));
      throw new EngineError('internal', `The stored ${kind} step could not be applied to the sprite, so nothing was changed`, undefined, { cause: err.toJSON() });
    }
  }

  /** Stores the engine's `save_chunks()` pieces (each at most `CHUNK_BYTES`), one row each. */
  private writeDoc(chunks: Uint8Array[]): void {
    this.sql.exec('DELETE FROM doc_chunks');
    chunks.forEach((part, i) => {
      if (part.byteLength > CHUNK_BYTES) throw new EngineError('internal', `A saved document piece is ${part.byteLength} bytes; rows hold at most ${CHUNK_BYTES}`);
      this.sql.exec('INSERT INTO doc_chunks (seq, data) VALUES (?, ?)', i, toBuffer(part));
    });
  }

  /** Stores a record inline when it is at most `INLINE_RECORD_BYTES`, else in `record_chunks`. */
  private writeRecord(seq: number, kind: RecordKind, bytes: Uint8Array): void {
    this.clearRecord(seq, kind);
    if (bytes.length <= INLINE_RECORD_BYTES) {
      this.sql.exec(`UPDATE history SET ${kind} = ?, ${kind}_parts = 0 WHERE seq = ?`, toBuffer(bytes), seq);
      return;
    }
    const parts = forEachChunk(bytes, (i, part) => this.sql.exec('INSERT INTO record_chunks (seq, kind, part, data) VALUES (?, ?, ?, ?)', seq, kind, i, part));
    this.sql.exec(`UPDATE history SET ${kind} = NULL, ${kind}_parts = ? WHERE seq = ?`, parts, seq);
  }

  private clearRecord(seq: number, kind: RecordKind): void {
    this.sql.exec(`UPDATE history SET ${kind} = NULL, ${kind}_parts = 0 WHERE seq = ?`, seq);
    this.sql.exec('DELETE FROM record_chunks WHERE seq = ? AND kind = ?', seq, kind);
  }

  private readRecord(seq: number, kind: RecordKind): Uint8Array {
    const row = this.sql.exec<{ data: ArrayBuffer | null; parts: number }>(`SELECT ${kind} AS data, ${kind}_parts AS parts FROM history WHERE seq = ?`, seq).toArray()[0];
    if (row?.data) return new Uint8Array(row.data);
    const bytes = this.readBlobRows(this.sql.exec<{ data: ArrayBuffer }>('SELECT data FROM record_chunks WHERE seq = ? AND kind = ? ORDER BY part', seq, kind));
    if (!row || bytes.length === 0) throw new EngineError('internal', `The stored ${kind} record is missing`);
    return bytes;
  }

  private readBlobRows(cursor: SqlStorageCursor<{ data: ArrayBuffer }>): Uint8Array {
    return joinBytes(cursor.toArray().map((row) => new Uint8Array(row.data)));
  }
}

/** What the key index shows of a sprite, as one comparable string. */
function indexCounts(s: IndexSummary): string {
  return `${s.width}x${s.height}:${s.frames}:${s.layers.length}`;
}

/** Concatenates byte arrays. */
function joinBytes(parts: Uint8Array[]): Uint8Array {
  const out = new Uint8Array(parts.reduce((n, p) => n + p.length, 0));
  let at = 0;
  for (const p of parts) {
    out.set(p, at);
    at += p.length;
  }
  return out;
}

/**
 * Passes `bytes` to `insert` in `CHUNK_BYTES` pieces, copying one piece at a time so only one copy
 * is alive beside the source buffer. Returns the number of pieces.
 */
function forEachChunk(bytes: Uint8Array, insert: (index: number, part: ArrayBuffer) => void): number {
  let index = 0;
  for (let at = 0; at < bytes.length; at += CHUNK_BYTES, index++) insert(index, toBuffer(bytes.subarray(at, at + CHUNK_BYTES)));
  return index;
}

function toBuffer(bytes: Uint8Array): ArrayBuffer {
  return bytes.slice().buffer as ArrayBuffer;
}

/** The engine's label for an unlabeled batch (Rust `default_label`). */
function defaultLabel(ops: Op[]): string {
  const first = ops[0]?.op ?? 'apply';
  return ops.length === 1 ? first : `${first} + ${ops.length - 1} more`;
}

/** The engine's name for an imported file (Rust `import_name`): no folders, no extension. */
export function importName(filename: string): string {
  const base = filename.split(/[/\\]/).pop() ?? filename;
  const dot = base.lastIndexOf('.');
  const stem = dot > 0 ? base.slice(0, dot) : base;
  // eslint-disable-next-line no-control-regex
  const clean = [...stem.replace(/[\u0000-\u001f\u007f-\u009f]/g, '')].slice(0, 120).join('');
  return clean.trim() === '' ? 'Imported' : clean;
}
