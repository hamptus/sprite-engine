// Loads the sprite engine (Rust compiled to WebAssembly) into the Worker. The `.wasm` file is
// bundled into the Worker as a compiled module and is never served as a route.

import wasmModule from './pkg/sprite_engine_bg.wasm';
import { initSync, memory_bytes, type WasmSession } from './pkg/sprite_engine.js';

export { WasmSession } from './pkg/sprite_engine.js';
export type { WasmApplyResult, WasmExportFile, WasmImport, WasmRenderResult, WasmRevertResult, WasmStreamedFile } from './pkg/sprite_engine.js';

/**
 * Every error code a caller can see. The first group comes from the Rust engine (`ErrorCode`);
 * Worker-level codes (such as `sprite_not_found` or `unauthorized`) are added to this list by the
 * code that raises them. `internal` also covers a WebAssembly trap.
 */
export const ERROR_CODES = [
  'invalid_input',
  'layer_not_found',
  'layer_ambiguous',
  'frame_out_of_range',
  'tag_not_found',
  'limit_exceeded',
  'incompatible_layer',
  'no_selection',
  'decode_failed',
  'history_empty',
  'internal',
  // Worker level.
  'sprite_not_found',
  'upload_not_found',
  'not_found',
  'unauthorized',
  'forbidden',
  'length_required',
] as const;

export type EngineErrorCode = (typeof ERROR_CODES)[number];

/**
 * `details.what` of a `limit_exceeded` error for a request that is too large to accept: a JSON body, an upload, or inline import data. HTTP answers these 413 and every other limit (sprite size, frames, layers, pixel bytes, export budget) 422.
 */
export const REQUEST_SIZE_LIMIT = 'request size';

/** A `limit_exceeded` error for a request over `maxBytes`. */
export function requestTooLarge(message: string, maxBytes: number): EngineError {
  return new EngineError('limit_exceeded', message, undefined, { what: REQUEST_SIZE_LIMIT, max_bytes: maxBytes });
}

/** True when `code` is one of `ERROR_CODES`. */
export function isErrorCode(code: unknown): code is EngineErrorCode {
  return typeof code === 'string' && (ERROR_CODES as readonly string[]).includes(code);
}

/** A structured engine failure. `message` says what went wrong and how to fix it. */
export class EngineError extends Error {
  readonly code: EngineErrorCode;
  /** Index of the failing operation within its batch. */
  readonly opIndex?: number;
  /** Extra structured data, such as the layer listing on a failed layer reference. */
  readonly details?: unknown;

  constructor(code: EngineErrorCode, message: string, opIndex?: number, details?: unknown) {
    super(message);
    this.name = 'EngineError';
    this.code = code;
    if (opIndex !== undefined) this.opIndex = opIndex;
    if (details !== undefined) this.details = details;
  }

  /** True when the engine trapped. The instance may hold half-updated state; discard it. */
  get trapped(): boolean {
    return this.code === 'internal' && (this.details as { trap?: unknown } | undefined)?.trap === true;
  }

  /** The wire form: `{ code, message, op_index?, details? }`. */
  toJSON(): { code: EngineErrorCode; message: string; op_index?: number; details?: unknown } {
    return {
      code: this.code,
      message: this.message,
      ...(this.opIndex !== undefined && { op_index: this.opIndex }),
      ...(this.details !== undefined && { details: this.details }),
    };
  }
}

let initialized = false;

/** Size of the engine's WebAssembly linear memory in bytes: its high-water mark, since it never shrinks. */
export function wasmMemoryBytes(): number {
  initEngine();
  return memory_bytes();
}

/** Instantiates the engine once per isolate. Later calls do nothing. */
export function initEngine(): void {
  if (initialized) return;
  initSync({ module: wasmModule });
  initialized = true;
}

/**
 * Converts anything an engine call threw into an `EngineError`. The engine throws a JSON string of
 * `{ code, message, op_index?, details? }`; a WebAssembly trap becomes `internal` with
 * `details.trap = true`; an `Error` carrying a known `code` (an `EngineError` that crossed Workers
 * RPC) keeps its code, op index, and details; anything else becomes `internal` with its message.
 */
export function parseEngineError(e: unknown): EngineError {
  if (e instanceof EngineError) return e;
  if (e instanceof WebAssembly.RuntimeError) {
    return new EngineError('internal', `The sprite engine trapped: ${e.message}`, undefined, { trap: true });
  }
  if (typeof e === 'string') {
    const wire = parseWire(e);
    if (wire) return wire;
    return new EngineError('internal', e);
  }
  if (e instanceof Error) {
    // Workers RPC rebuilds a thrown error as a plain `Error` but keeps its own properties, so an
    // `EngineError` thrown in a Durable Object arrives with its `code`, `opIndex`, and `details`.
    const { code, opIndex, details } = e as Error & { code?: unknown; opIndex?: unknown; details?: unknown };
    if (isErrorCode(code)) return new EngineError(code, e.message, typeof opIndex === 'number' ? opIndex : undefined, details ?? undefined);
    return new EngineError('internal', e.message);
  }
  return new EngineError('internal', `Unexpected engine failure: ${String(e)}`);
}

function parseWire(text: string): EngineError | undefined {
  let value: unknown;
  try {
    value = JSON.parse(text);
  } catch {
    return undefined;
  }
  if (typeof value !== 'object' || value === null) return undefined;
  const { code, message, op_index, details } = value as Record<string, unknown>;
  if (typeof code !== 'string' || typeof message !== 'string') return undefined;
  const opIndex = typeof op_index === 'number' ? op_index : undefined;
  if (!isErrorCode(code)) {
    // An unknown code means the engine and this file disagree; keep what was sent for debugging.
    return new EngineError('internal', message, opIndex, { code, ...(details != null && { details }) });
  }
  return new EngineError(code, message, opIndex, details ?? undefined);
}

/** Metadata of a rendered preview (the engine's `RenderedImage` without the PNG). */
export interface RenderMeta {
  /** Image width in pixels. */
  width: number;
  /** Image height in pixels. */
  height: number;
  /** Output pixels per sprite pixel. */
  scale: number;
  /** The frames shown, in the order they appear (a tag strip lists the tag's frames). */
  frames: number[];
  /** Whether coordinate rulers were drawn along the top and left. */
  rulers: boolean;
}

/** A rendered preview: PNG bytes plus parsed metadata. */
export interface RenderedPreview extends RenderMeta {
  png: Uint8Array;
}

/**
 * Renders a preview with `PreviewOptions` (an object, serialized here) and parses its metadata.
 * Throws whatever the engine throws; pass it to `parseEngineError`.
 */
export function renderPreview(session: WasmSession, opts: object = {}): RenderedPreview {
  const { png, meta_json } = session.render(JSON.stringify(opts));
  const meta = JSON.parse(meta_json) as RenderMeta;
  return { png, width: meta.width, height: meta.height, scale: meta.scale, frames: meta.frames, rulers: meta.rulers };
}
