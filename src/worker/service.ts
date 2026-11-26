// The service layer shared by the HTTP API and the MCP server. Plain functions: each takes `env`, the authenticated `keyId`, and untrusted input, validates the input envelope with the zod schemas in `schema.ts`, calls the sprite's Durable Object, and returns plain data. Every failure is thrown as an `EngineError`, including errors that crossed Durable Object RPC.
//
// Isolation: Durable Object names are `${keyId}:${spriteId}` and R2 paths start with the key id. Both are built here only from the authenticated key id, never from caller input.

import { EngineError, parseEngineError, type RenderedPreview } from './engine';
import { base64ToBytes, randomId } from './encoding';
import { publicError } from './errors';
import { deleteUpload, signExport, takeUpload, type ExportedFile, type StoredExportFile } from './files';
import type { SpriteListEntry } from './key-index';
import {
  ApplyOpsInputSchema,
  CreateSpecSchema,
  ExportOptionsSchema,
  ImportInputSchema,
  PreviewOptionsSchema,
  ReadRequestSchema,
  SPRITE_ID_PATTERN,
  validate,
} from './schema';
import type {
  ApplyOutcome,
  CreateSpec,
  EngineErrorJson,
  ExportOptions,
  ImportSpec,
  Op,
  PaletteFileFormat,
  PreviewOptions,
  ReadRequest,
  ReadResult,
  SpriteSummary,
  UndoOutcome,
} from './sprite-session';

/** Largest inline (`data_base64`) import, decoded: 256 KB. Larger files go through an upload. */
export const MAX_INLINE_BYTES = 256 * 1024;

/** Import formats that replace an existing sprite's palette instead of creating a sprite. */
export const PALETTE_IMPORT_FORMATS = {
  palette_gpl: 'gpl',
  palette_pal: 'pal',
  palette_hex: 'hex',
} as const satisfies Record<string, PaletteFileFormat>;

export interface CreatedSprite {
  sprite_id: string;
  summary: SpriteSummary;
}

export interface ImportResult {
  sprite_id: string;
  summary: SpriteSummary;
  /** Data from the file that the engine could not keep. */
  warnings: string[];
  /** True when a palette file replaced an existing sprite's palette (no sprite was created). */
  palette_replaced?: true;
}

type Services = Pick<Env, 'SPRITE_SESSION' | 'KEY_INDEX' | 'FILES' | 'FILE_URL_SECRET'>;

/** Creates a sprite from a `CreateSpec`. */
export async function createSprite(env: Services, keyId: string, spec: unknown): Promise<CreatedSprite> {
  const valid = validate(CreateSpecSchema, spec, 'create spec') as CreateSpec;
  const spriteId = newSpriteId();
  const summary = await call(() => stub(env, keyId, spriteId).create(keyId, spriteId, valid));
  return { sprite_id: spriteId, summary: summary as SpriteSummary };
}

/**
 * Imports a file given as `upload_id` (from `POST /v1/uploads`) or `data_base64` (at most `MAX_INLINE_BYTES` decoded). Creates a new sprite, except with a palette format (`spec.format` of `palette_gpl`, `palette_pal`, or `palette_hex`) and a `sprite_id`, which replaces that sprite's palette as one undo step.
 */
export async function importSprite(env: Services, keyId: string, input: unknown): Promise<ImportResult> {
  const valid = validate(ImportInputSchema, input, 'import request');
  const spec = (valid.spec ?? {}) as ImportSpec;
  const paletteFormat = typeof spec.format === 'string' ? PALETTE_IMPORT_FORMATS[spec.format as keyof typeof PALETTE_IMPORT_FORMATS] : undefined;
  if (paletteFormat && !valid.sprite_id) {
    throw new EngineError('invalid_input', `Format "${String(spec.format)}" replaces the palette of an existing sprite; give its sprite_id.`);
  }
  if (!paletteFormat && valid.sprite_id) {
    throw new EngineError('invalid_input', 'sprite_id is only used with a palette format (palette_gpl, palette_pal, palette_hex); other imports create a new sprite, so leave sprite_id out.');
  }

  const bytes = valid.upload_id !== undefined ? await takeUpload(env, keyId, valid.upload_id) : decodeInline(valid.data_base64!);

  let result: ImportResult;
  if (paletteFormat) {
    const spriteId = valid.sprite_id!;
    const outcome = (await call(() => sprite(env, keyId, spriteId).applyPaletteFile(bytes, paletteFormat))) as ApplyOutcome;
    result = { sprite_id: spriteId, summary: outcome.result.summary, warnings: [], palette_replaced: true };
  } else {
    const spriteId = newSpriteId();
    const out = (await call(() => stub(env, keyId, spriteId).importFile(keyId, spriteId, bytes, spec))) as { summary: SpriteSummary; warnings: string[] };
    result = { sprite_id: spriteId, summary: out.summary, warnings: out.warnings };
  }
  if (valid.upload_id !== undefined) await deleteUpload(env, keyId, valid.upload_id);
  return result;
}

/** Applies a batch of operations as one undo step, optionally rendering a preview of the result. */
export async function applyOps(env: Services, keyId: string, spriteId: string, input: unknown): Promise<ApplyOutcome> {
  const valid = validate(ApplyOpsInputSchema, input, 'ops request');
  const preview = valid.preview === true ? {} : valid.preview ? (valid.preview as PreviewOptions) : undefined;
  const outcome = (await call(() => sprite(env, keyId, spriteId).apply(valid.ops as Op[], valid.label, preview))) as ApplyOutcome;
  // The edit was saved, so a failed preview is reported rather than thrown; an internal one loses its detail like any other internal error.
  if (outcome.preview_error) outcome.preview_error = publicError(JSON.stringify(outcome.preview_error), 'apply_ops:preview').toJSON() as EngineErrorJson;
  return outcome;
}

/** Undoes the newest step. `undone: false` with a reason when there is nothing to undo. */
export async function undo(env: Services, keyId: string, spriteId: string): Promise<UndoOutcome> {
  return (await call(() => sprite(env, keyId, spriteId).undo())) as UndoOutcome;
}

/** Redoes the oldest undone step. `undone: false` with a reason when there is nothing to redo. */
export async function redo(env: Services, keyId: string, spriteId: string): Promise<UndoOutcome> {
  return (await call(() => sprite(env, keyId, spriteId).redo())) as UndoOutcome;
}

/** Renders a PNG preview from `PreviewOptions`. Previews are returned, never stored. */
export async function preview(env: Services, keyId: string, spriteId: string, opts: unknown = {}): Promise<RenderedPreview> {
  const valid = validate(PreviewOptionsSchema, opts ?? {}, 'preview options') as PreviewOptions;
  return (await call(() => sprite(env, keyId, spriteId).render(valid))) as RenderedPreview;
}

/** Reads structure, palette, or pixels from a `ReadRequest`. */
export async function read(env: Services, keyId: string, spriteId: string, req: unknown = {}): Promise<ReadResult> {
  const valid = validate(ReadRequestSchema, req ?? {}, 'read request') as ReadRequest;
  return (await call(() => sprite(env, keyId, spriteId).read(valid))) as ReadResult;
}

/**
 * Exports with `ExportOptions` and returns the files with signed download URLs on `origin` (the public origin of this service, such as `https://sprites.example.com`). The sprite's Durable Object writes the files to R2 itself and returns only their metadata, so no export bytes cross RPC.
 */
export async function exportSprite(env: Services, keyId: string, spriteId: string, opts: unknown, origin: string): Promise<ExportedFile[]> {
  const valid = validate(ExportOptionsSchema, opts, 'export options') as ExportOptions;
  const files = (await call(() => sprite(env, keyId, spriteId).exportFiles(valid))) as StoredExportFile[];
  return call(() => signExport(env, keyId, files, origin));
}

/** This key's sprites, most recently used first. */
export async function listSprites(env: Services, keyId: string): Promise<SpriteListEntry[]> {
  return (await call(() => env.KEY_INDEX.get(env.KEY_INDEX.idFromName(keyId)).list())) as SpriteListEntry[];
}

/** Deletes a sprite and its history. Its exports stay downloadable until they expire. */
export async function deleteSprite(env: Services, keyId: string, spriteId: string): Promise<void> {
  await call(() => sprite(env, keyId, spriteId).destroy());
}

/** A new sprite id: `spr_` + 16 random bytes in URL-safe base64. */
export function newSpriteId(): string {
  return randomId('spr_');
}

function stub(env: Services, keyId: string, spriteId: string) {
  return env.SPRITE_SESSION.get(env.SPRITE_SESSION.idFromName(`${keyId}:${spriteId}`));
}

/** The stub of an existing sprite. A malformed id cannot exist, so it is `sprite_not_found` too. */
function sprite(env: Services, keyId: string, spriteId: string) {
  if (typeof spriteId !== 'string' || !SPRITE_ID_PATTERN.test(spriteId)) {
    throw new EngineError('sprite_not_found', `No sprite "${String(spriteId).slice(0, 64)}". Sprite ids look like "spr_" followed by 22 characters; list them with list_sprites.`);
  }
  return stub(env, keyId, spriteId);
}

function decodeInline(text: string): Uint8Array {
  // Refuse before decoding when the text alone is clearly too long (4 characters per 3 bytes).
  if (text.length > Math.ceil(MAX_INLINE_BYTES / 3) * 4 + 1024) throw inlineTooLarge();
  const bytes = base64ToBytes(text);
  if (!bytes) throw new EngineError('invalid_input', 'data_base64 is not valid base64.');
  if (bytes.byteLength > MAX_INLINE_BYTES) throw inlineTooLarge();
  return bytes;
}

function inlineTooLarge(): EngineError {
  return new EngineError(
    'limit_exceeded',
    `Inline data_base64 may hold at most ${MAX_INLINE_BYTES} bytes (256 KB) once decoded. Upload larger files with POST /v1/uploads and import them by upload_id.`,
    undefined,
    { max_bytes: MAX_INLINE_BYTES },
  );
}

/** Runs a Durable Object or R2 call and rethrows any failure as an `EngineError`. */
export async function call<T>(fn: () => Promise<T> | T): Promise<T> {
  try {
    return await fn();
  } catch (e) {
    throw parseEngineError(e);
  }
}
