import { type FC, useEffect, useRef, useState } from 'hono/jsx/dom';
import { Crop, Grid, History, Pause, Play, Plus, Trash2 } from './icons';
import type { SpriteTabSession, ToolSettings } from '../wasm/engineClient';

interface MiniPreviewPanelProps {
  session: SpriteTabSession;
  revision: number;
  settings: ToolSettings;
  onUpdateSettings: (patch: Partial<ToolSettings>) => void;
  onNotify?: (msg: string) => void;
}

export const MiniPreviewPanel: FC<MiniPreviewPanelProps> = ({
  session,
  revision,
  settings,
  onUpdateSettings,
  onNotify,
}) => {
  const previewCanvasRef = useRef<HTMLCanvasElement | null>(null);
  const [playing, setPlaying] = useState(true);
  const [selectedTagId, setSelectedTagId] = useState<number | null>(null);
  const [previewSeqIdx, setPreviewSeqIdx] = useState(0);
  const [inspectorTab, setInspectorTab] = useState<'history' | 'slices' | 'tileset'>('history');

  const { state } = session;

  const sequence = session.playbackSequence(selectedTagId);
  const effectiveFrame = playing
    ? (sequence[previewSeqIdx % Math.max(1, sequence.length)] ?? state.activeFrame)
    : state.activeFrame;

  useEffect(() => {
    if (!playing || sequence.length <= 1) return;
    const frameIdx = sequence[previewSeqIdx % sequence.length] ?? 0;
    const duration = Math.max(20, state.frames[frameIdx]?.durationMs ?? 100);
    const timer = window.setTimeout(() => {
      setPreviewSeqIdx((i) => (i + 1) % sequence.length);
    }, duration);
    return () => window.clearTimeout(timer);
  }, [playing, previewSeqIdx, sequence, state.frames]);

  useEffect(() => {
    const canvas = previewCanvasRef.current;
    if (!canvas) return;
    canvas.width = state.width;
    canvas.height = state.height;
    const ctx = canvas.getContext('2d');
    if (!ctx) return;
    const rgba = session.renderFrameRgba(Math.min(effectiveFrame, state.frames.length - 1));
    const clamped = new Uint8ClampedArray(rgba.byteLength);
    clamped.set(rgba);
    ctx.putImageData(new ImageData(clamped, state.width, state.height), 0, 0);
  }, [effectiveFrame, revision, session, state.frames.length, state.height, state.width]);

  const activeTileset = state.tilesets[0] ?? null;

  return (
    <div className="flex-1 min-h-0 flex flex-col overflow-hidden">
      <section className="p-2.5 border-b border-zinc-800 flex flex-col gap-2 shrink-0">
        <div className="flex items-center justify-between">
          <span className="text-[11px] font-semibold uppercase tracking-wider text-zinc-400">
            Live Preview
          </span>
          <div className="flex items-center gap-1">
            <select
              aria-label="Preview Tag"
              value={selectedTagId ?? ''}
              onChange={(e) => {
                const val = (e.currentTarget as HTMLSelectElement).value;
                setSelectedTagId(val ? Number(val) : null);
                setPreviewSeqIdx(0);
              }}
              className="bg-zinc-950 border border-zinc-800 rounded px-1.5 py-0.5 text-[10px] text-zinc-300 max-w-28"
            >
              <option value="">All ({state.frames.length}f)</option>
              {state.tags.map((t) => (
                <option key={t.id} value={t.id}>
                  {t.name} ({t.direction})
                </option>
              ))}
            </select>
            <button
              type="button"
              onClick={() => setPlaying((p) => !p)}
              title={playing ? 'Pause Mini Preview' : 'Play Mini Preview'}
              className="p-1 rounded bg-zinc-900 hover:bg-zinc-800 border border-zinc-800 text-zinc-300"
            >
              {playing ? <Pause className="w-3 h-3" /> : <Play className="w-3 h-3" />}
            </button>
          </div>
        </div>

        <div className="h-28 rounded-md border border-zinc-800 checkerboard-dark flex items-center justify-center overflow-hidden p-2">
          <canvas
            ref={previewCanvasRef}
            className="max-w-full max-h-full object-contain pixelated"
            style={{
              width: state.width <= 48 ? state.width * 2.5 : state.width,
              height: state.height <= 48 ? state.height * 2.5 : state.height,
            }}
          />
        </div>
      </section>

      <div className="flex border-b border-zinc-800 bg-zinc-950 text-[11px] shrink-0">
        <button
          type="button"
          onClick={() => setInspectorTab('history')}
          className={`flex-1 py-1.5 flex items-center justify-center gap-1 border-b-2 transition-colors ${
            inspectorTab === 'history'
              ? 'border-indigo-500 text-zinc-100 bg-zinc-900/60'
              : 'border-transparent text-zinc-500 hover:text-zinc-300'
          }`}
        >
          <History className="w-3 h-3" /> History
        </button>
        <button
          type="button"
          onClick={() => setInspectorTab('slices')}
          className={`flex-1 py-1.5 flex items-center justify-center gap-1 border-b-2 transition-colors ${
            inspectorTab === 'slices'
              ? 'border-indigo-500 text-zinc-100 bg-zinc-900/60'
              : 'border-transparent text-zinc-500 hover:text-zinc-300'
          }`}
        >
          <Crop className="w-3 h-3" /> Slices ({state.slices.length})
        </button>
        <button
          type="button"
          onClick={() => setInspectorTab('tileset')}
          className={`flex-1 py-1.5 flex items-center justify-center gap-1 border-b-2 transition-colors ${
            inspectorTab === 'tileset'
              ? 'border-indigo-500 text-zinc-100 bg-zinc-900/60'
              : 'border-transparent text-zinc-500 hover:text-zinc-300'
          }`}
        >
          <Grid className="w-3 h-3" /> Tiles
        </button>
      </div>

      <div className="flex-1 min-h-0 overflow-y-auto p-2 text-xs">
        {inspectorTab === 'history' && (
          <div className="flex flex-col gap-0.5">
            {state.history.map((entry) => (
              <button
                key={entry.index}
                type="button"
                onClick={() => session.jumpHistory(entry.index)}
                className={`px-2 py-1 rounded text-left flex items-center justify-between text-[11px] transition-colors ${
                  entry.active
                    ? 'bg-indigo-600/25 border border-indigo-500/40 text-indigo-200 font-medium'
                    : entry.index > state.historyIndex
                      ? 'text-zinc-600 hover:bg-zinc-900'
                      : 'text-zinc-300 hover:bg-zinc-900'
                }`}
              >
                <span className="truncate">{entry.label}</span>
                <span className="text-[10px] font-mono text-zinc-500">#{entry.index}</span>
              </button>
            ))}
          </div>
        )}

        {inspectorTab === 'slices' && (
          <div className="flex flex-col gap-2">
            {state.slices.length === 0 ? (
              <p className="text-[11px] text-zinc-500 leading-relaxed">
                Select the <strong>9-Slice Tool (Shift+S)</strong> and drag on the canvas to define
                UI 9-patch regions and pivots.
              </p>
            ) : (
              state.slices.map((s) => (
                <div
                  key={s.id}
                  className="p-2 rounded bg-zinc-900 border border-zinc-800 flex flex-col gap-1.5"
                >
                  <div className="flex items-center justify-between gap-1">
                    <input
                      type="text"
                      value={s.name}
                      onChange={(e) =>
                        session.updateSlice({
                          ...s,
                          name: (e.currentTarget as HTMLInputElement).value,
                        })
                      }
                      className="bg-zinc-950 border border-zinc-800 rounded px-1.5 py-0.5 text-[11px] text-zinc-100 flex-1 min-w-0"
                    />
                    <button
                      type="button"
                      onClick={() => session.removeSlice(s.id)}
                      className="p-1 rounded hover:bg-zinc-800 text-zinc-400 hover:text-red-400"
                    >
                      <Trash2 className="w-3 h-3" />
                    </button>
                  </div>
                  <div className="text-[10px] font-mono text-zinc-400">
                    Bounds: {s.x},{s.y} ({s.width}×{s.height})
                  </div>
                  <label className="flex items-center gap-1.5 text-[11px] text-zinc-300">
                    <input
                      type="checkbox"
                      checked={s.center !== null}
                      onChange={(e) =>
                        session.updateSlice({
                          ...s,
                          center: (e.currentTarget as HTMLInputElement).checked
                            ? [
                                2,
                                2,
                                Math.max(1, s.width - 4),
                                Math.max(1, s.height - 4),
                              ]
                            : null,
                        })
                      }
                    />
                    9-Slice Center Grid
                  </label>
                </div>
              ))
            )}
          </div>
        )}

        {inspectorTab === 'tileset' && (
          <div className="flex flex-col gap-2">
            {!activeTileset ? (
              <div className="flex flex-col gap-2">
                <p className="text-[11px] text-zinc-500">
                  Add a Tilemap layer to build grid-aligned levels and reusable tilesets.
                </p>
                <button
                  type="button"
                  onClick={() => {
                    session.addTilemapLayer('Tilemap 1', 8, 8);
                    onUpdateSettings({ tool: 'tile_paint' });
                  }}
                  className="px-2.5 py-1.5 rounded bg-indigo-600 hover:bg-indigo-500 text-white text-xs font-medium flex items-center justify-center gap-1"
                >
                  <Plus className="w-3.5 h-3.5" /> New 8×8 Tilemap Layer
                </button>
              </div>
            ) : (
              <div className="flex flex-col gap-2">
                <div className="flex items-center justify-between text-[11px] text-zinc-300">
                  <span>
                    {activeTileset.name} ({activeTileset.tileWidth}×{activeTileset.tileHeight})
                  </span>
                  <button
                    type="button"
                    onClick={() => {
                      try {
                        const newIdx = session.captureSelectionToTileset(activeTileset.id);
                        onUpdateSettings({ tool: 'tile_paint', tileIndex: newIdx });
                      } catch (err) {
                        onNotify?.(
                          err instanceof Error ? err.message : String(err)
                        );
                      }
                    }}
                    className="px-1.5 py-0.5 rounded bg-zinc-800 hover:bg-zinc-700 text-[10px] text-indigo-300"
                  >
                    + Capture Tile
                  </button>
                </div>
                <div className="grid grid-cols-5 gap-1">
                  {Array.from({ length: activeTileset.tileCount }).map((_, idx) => (
                    <TileSwatch
                      key={`${activeTileset.id}-${idx}-${revision}`}
                      session={session}
                      tilesetId={activeTileset.id}
                      tileIndex={idx}
                      tileW={activeTileset.tileWidth}
                      tileH={activeTileset.tileHeight}
                      selected={settings.tileIndex === idx}
                      onSelect={() => onUpdateSettings({ tool: 'tile_paint', tileIndex: idx })}
                    />
                  ))}
                </div>
              </div>
            )}
          </div>
        )}
      </div>
    </div>
  );
};

const TileSwatch: FC<{
  session: SpriteTabSession;
  tilesetId: number;
  tileIndex: number;
  tileW: number;
  tileH: number;
  selected: boolean;
  onSelect: () => void;
}> = ({ session, tilesetId, tileIndex, tileW, tileH, selected, onSelect }) => {
  const ref = useRef<HTMLCanvasElement | null>(null);

  useEffect(() => {
    const c = ref.current;
    if (!c) return;
    c.width = tileW;
    c.height = tileH;
    const ctx = c.getContext('2d');
    if (!ctx) return;
    try {
      const rgba = session.renderTileRgba(tilesetId, tileIndex);
      const clamped = new Uint8ClampedArray(rgba.byteLength);
      clamped.set(rgba);
      ctx.putImageData(new ImageData(clamped, tileW, tileH), 0, 0);
    } catch {
      // Ignore empty tile errors
    }
  }, [session, tileH, tileIndex, tileW, tilesetId]);

  return (
    <button
      type="button"
      title={tileIndex === 0 ? 'Tile #0 (Empty Eraser)' : `Tile #${tileIndex}`}
      onClick={onSelect}
      className={`h-9 rounded border checkerboard-dark flex items-center justify-center p-1 relative ${
        selected
          ? 'border-indigo-400 ring-1 ring-indigo-400'
          : 'border-zinc-800 hover:border-zinc-600'
      }`}
    >
      <canvas ref={ref} className="w-full h-full object-contain pixelated" />
      <span className="absolute bottom-0 right-0.5 text-[8px] font-mono text-zinc-400">
        {tileIndex}
      </span>
    </button>
  );
};
