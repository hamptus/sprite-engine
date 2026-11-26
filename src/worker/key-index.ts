// The list of one API key's sprites. One `KeyIndex` Durable Object per key id, so `list_sprites`
// reads a single small table instead of scanning sprite objects. `SpriteSession` keeps it current.

import { DurableObject } from 'cloudflare:workers';

/** One sprite in a key's list. Times are ISO 8601 strings. */
export interface SpriteListEntry {
  sprite_id: string;
  name: string;
  width: number;
  height: number;
  frames: number;
  /** Number of layers. */
  layers: number;
  created_at: string;
  /** Last use: the last edit, or a read (reads refresh it at most once an hour). */
  last_used_at: string;
}

/** The parts of a `SpriteSummary` the list shows. */
export interface IndexSummary {
  width: number;
  height: number;
  frames: number;
  layers: readonly unknown[];
}

type Row = SpriteListEntry & Record<string, SqlStorageValue>;

export class KeyIndex extends DurableObject<Env> {
  private readonly sql: SqlStorage;

  constructor(ctx: DurableObjectState, env: Env) {
    super(ctx, env);
    this.sql = ctx.storage.sql;
    this.sql.exec(
      `CREATE TABLE IF NOT EXISTS sprites (
        sprite_id TEXT PRIMARY KEY,
        name TEXT NOT NULL,
        width INTEGER NOT NULL,
        height INTEGER NOT NULL,
        frames INTEGER NOT NULL,
        layers INTEGER NOT NULL,
        created_at TEXT NOT NULL,
        last_used_at TEXT NOT NULL
      )`,
    );
  }

  /** Adds a sprite, or replaces the entry with the same id. */
  add(entry: SpriteListEntry): void {
    this.sql.exec(
      `INSERT OR REPLACE INTO sprites (sprite_id, name, width, height, frames, layers, created_at, last_used_at)
       VALUES (?, ?, ?, ?, ?, ?, ?, ?)`,
      entry.sprite_id,
      entry.name,
      entry.width,
      entry.height,
      entry.frames,
      entry.layers,
      entry.created_at,
      entry.last_used_at,
    );
  }

  /** Updates a sprite's size, counts, and last use. Returns false (and does nothing) for an id that is not listed. */
  touch(spriteId: string, summary: IndexSummary): boolean {
    return this.sql.exec(
      'UPDATE sprites SET width = ?, height = ?, frames = ?, layers = ?, last_used_at = ? WHERE sprite_id = ?',
      summary.width,
      summary.height,
      summary.frames,
      summary.layers.length,
      new Date().toISOString(),
      spriteId,
    ).rowsWritten > 0;
  }

  /** Removes a sprite. Removing an id that is not listed is not an error. */
  remove(spriteId: string): void {
    this.sql.exec('DELETE FROM sprites WHERE sprite_id = ?', spriteId);
  }

  /** Every sprite of this key, most recently used first. */
  list(): SpriteListEntry[] {
    return this.sql
      .exec<Row>('SELECT * FROM sprites ORDER BY last_used_at DESC, sprite_id')
      .toArray()
      .map((row) => ({
        sprite_id: row.sprite_id,
        name: row.name,
        width: row.width,
        height: row.height,
        frames: row.frames,
        layers: row.layers,
        created_at: row.created_at,
        last_used_at: row.last_used_at,
      }));
  }
}
