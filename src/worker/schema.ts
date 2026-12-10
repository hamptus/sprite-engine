// Zod schemas for request envelopes. They check shape and size only: field names (mirroring the definitions in `schema/engine.schema.json`, which a test keeps in step), required fields, ids, and limits. Deep validation, including every operation in `ops`, is left to the engine, whose errors name the failing field path and the accepted forms.

import { z } from 'zod';
import { EngineError } from './engine';

/** `spr_` + 16 random bytes in URL-safe base64. */
export const SPRITE_ID_PATTERN = /^spr_[A-Za-z0-9_-]{22}$/;
/** Most operations in one batch. */
export const MAX_OPS = 1000;
/** Longest undo label. */
export const MAX_LABEL_CHARS = 256;

/** A sprite id. */
export const SpriteIdSchema = z.string().regex(SPRITE_ID_PATTERN, 'must be a sprite id like "spr_" followed by 22 characters, as returned by create or import');

const any = z.unknown().optional();

/** `CreateSpec`. */
export const CreateSpecSchema = z.strictObject({
  width: z.int().min(1).max(1024),
  height: z.int().min(1).max(1024),
  name: z.string().max(256).nullable().optional(),
  color_mode: any,
  palette: any,
  background: any,
  palette_lock: z.boolean().optional(),
});

/** `PasteSpec`: where an imported or copied layer goes in an existing sprite. Checked by the engine. */
export const PasteSpecSchema = z.strictObject({
  name: z.string().max(256).nullable().optional(),
  frame: any,
  x: any,
  y: any,
});

/**
 * `ImportSpec`. `format` is checked by the engine, except the service-level palette formats (`palette_gpl`, `palette_pal`, `palette_hex`) that replace an existing sprite's palette.
 */
export const ImportSpecSchema = z.strictObject({
  filename: z.string().max(1024).optional(),
  format: any,
});

/** `PreviewOptions`. */
export const PreviewOptionsSchema = z.strictObject({
  frames: any,
  layout: any,
  scale: any,
  style: any,
  background: any,
  rulers: any,
  checkerboard: any,
  grid: any,
  frame_labels: any,
  layers: any,
  include_hidden: any,
  onion: any,
});

/** `ReadRequest`. */
export const ReadRequestSchema = z.strictObject({
  include: any,
  pixels: any,
});

/** `ExportOptions`. */
export const ExportOptionsSchema = z.strictObject({
  format: z.string(),
  filename: z.string().max(256).nullable().optional(),
  frames: any,
  layers: any,
  scale: any,
  sheet: any,
});

/** Input of `applyOps`. `preview: true` renders with default options. */
export const ApplyOpsInputSchema = z.strictObject({
  ops: z
    .array(z.record(z.string(), z.unknown()), { error: 'ops must be an array of operation objects' })
    .min(1, 'ops must hold at least one operation')
    .max(MAX_OPS, `ops may hold at most ${MAX_OPS} operations; split the work into several batches`),
  label: z.string().max(MAX_LABEL_CHARS).optional(),
  preview: z.union([z.boolean(), PreviewOptionsSchema]).nullable().optional(),
});

/** Input of `importSprite`: exactly one source out of `upload_id`, `data_base64`, and `from_sprite_id`. */
export const ImportInputSchema = z
  .strictObject({
    upload_id: z.string().max(64).optional(),
    data_base64: z.string().optional(),
    from_sprite_id: SpriteIdSchema.optional(),
    spec: ImportSpecSchema.optional(),
    sprite_id: SpriteIdSchema.optional(),
    as_layer: PasteSpecSchema.optional(),
  })
  .refine((v) => [v.upload_id, v.data_base64, v.from_sprite_id].filter((s) => s !== undefined).length === 1, {
    message: 'give exactly one source: data_base64, upload_id (from POST /v1/uploads), or from_sprite_id (another sprite of yours)',
  });

export type ApplyOpsInput = z.infer<typeof ApplyOpsInputSchema>;
export type ImportInput = z.infer<typeof ImportInputSchema>;

/** Parses `value` with `schema`, or throws `invalid_input` naming the first bad field. */
export function validate<S extends z.ZodType>(schema: S, value: unknown, what: string): z.infer<S> {
  const parsed = schema.safeParse(value);
  if (parsed.success) return parsed.data;
  const issues = parsed.error.issues.map((issue) => ({ path: issue.path.map(String).join('.'), message: issue.message }));
  const first = issues[0];
  const where = first?.path ? ` at "${first.path}"` : '';
  throw new EngineError('invalid_input', `Invalid ${what}${where}: ${first?.message ?? 'malformed input'}.`, undefined, { issues });
}
