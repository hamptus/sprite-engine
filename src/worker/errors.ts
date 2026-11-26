// Turns any thrown value into the error a caller is allowed to see. Errors with a known, non-internal code (engine errors such as `layer_not_found`, and Worker errors such as `sprite_not_found`) pass through unchanged, because their messages are written for the caller. Everything else (a storage failure, a bug, a WebAssembly trap, an engine code this Worker does not know) becomes a generic `internal` error with an `error_id`, and the real detail is only logged.

import { EngineError, parseEngineError } from './engine';
import { randomId } from './encoding';

/** The message of every `internal` error a caller sees. */
export const INTERNAL_MESSAGE =
  'Something went wrong on the server. The request may or may not have taken effect: read the sprite (or list sprites) to check, then retry. If it keeps failing, report the error_id.';

/** The caller-safe form of `e`. `where` names the entry point in the log line. */
export function publicError(e: unknown, where: string): EngineError {
  const err = parseEngineError(e);
  if (err.code !== 'internal') return err;
  const errorId = randomId('err_', 9);
  console.error(JSON.stringify({ event: 'internal_error', where, error_id: errorId, message: err.message, details: err.details ?? null }));
  return new EngineError('internal', INTERNAL_MESSAGE, undefined, { error_id: errorId });
}
