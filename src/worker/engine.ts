// Loads the sprite engine (Rust compiled to WebAssembly) into the Worker. The `.wasm` file is
// bundled into the Worker as a compiled module and is never served as a route.

import wasmModule from './pkg/sprite_engine_bg.wasm';
import { initSync } from './pkg/sprite_engine.js';

export { WasmSession } from './pkg/sprite_engine.js';
export type { WasmApplyResult, WasmExportFile, WasmImport, WasmRevertResult } from './pkg/sprite_engine.js';

/** Error codes the engine reports. `internal` also covers a WebAssembly trap. */
export type EngineErrorCode =
  | 'invalid_input'
  | 'layer_not_found'
  | 'layer_ambiguous'
  | 'frame_out_of_range'
  | 'tag_not_found'
  | 'limit_exceeded'
  | 'incompatible_layer'
  | 'no_selection'
  | 'decode_failed'
  | 'history_empty'
  | 'internal';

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

/** Instantiates the engine once per isolate. Later calls do nothing. */
export function initEngine(): void {
  if (initialized) return;
  initSync({ module: wasmModule });
  initialized = true;
}

/**
 * Converts anything an engine call threw into an `EngineError`. The engine throws a JSON string of
 * `{ code, message, op_index?, details? }`; a WebAssembly trap becomes `internal` with
 * `details.trap = true`; anything else becomes `internal` with its message.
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
  if (e instanceof Error) return new EngineError('internal', e.message);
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
  return new EngineError(code as EngineErrorCode, message, typeof op_index === 'number' ? op_index : undefined, details ?? undefined);
}
