import { type FC, useLayoutEffect, useMemo, useRef, useState } from 'hono/jsx/dom';
import {
  ChevronDown,
  ChevronRight,
  ChevronUp,
  Copy,
  Eye,
  EyeOff,
  FolderPlus,
  Grid,
  ImagePlus,
  Layers,
  Link2,
  Lock,
  Merge,
  Pause,
  Play,
  Plus,
  SkipBack,
  SkipForward,
  Tag,
  Trash2,
  Unlink,
  Unlock,
} from './icons';
import {
  ALL_BLEND_MODES,
  type BlendModeName,
  type LayerState,
  type SpriteTabSession,
} from '../wasm/engineClient';

interface TimelineDockProps {
  session: SpriteTabSession;
  revision: number;
  isPlaying: boolean;
  onTogglePlay: () => void;
  onNotify?: (msg: string) => void;
}

export const TimelineDock: FC<TimelineDockProps> = ({
  session,
  revision,
  isPlaying,
  onTogglePlay,
  onNotify,
}) => {
  void revision;
  const { state } = session;
  const refInputRef = useRef<HTMLInputElement | null>(null);
  const layerRenameInputRef = useRef<HTMLInputElement | null>(null);

  const [selectedFrameRange, setSelectedFrameRange] = useState<[number, number] | null>(null);
  const [showOnionPopover, setShowOnionPopover] = useState(false);
  const [showAddTagForm, setShowAddTagForm] = useState(false);
  const [tagName, setTagName] = useState('Walk');
  const [tagDir, setTagDir] = useState<'Forward' | 'Reverse' | 'PingPong'>('Forward');
  const [tagColor, setTagColor] = useState('#6366F1');
  const [renamingLayerId, setRenamingLayerId] = useState<number | null>(null);
  const [layerNameDraft, setLayerNameDraft] = useState('');

  const activeLayerIndex = state.layers.findIndex((l) => l.id === state.activeLayerId);
  const activeLayer: LayerState | undefined =
    activeLayerIndex >= 0 ? state.layers[activeLayerIndex] : undefined;
  const activeFrameObj = state.frames[state.activeFrame];

  const { displayLayers, layerDepths } = useMemo(() => {
    const byId = new Map<number, LayerState>();
    for (const l of state.layers) {
      byId.set(l.id, l);
    }
    const depths = new Map<number, number>();
    const visible: LayerState[] = [];
    const maxHops = state.layers.length + 1;

    for (let i = state.layers.length - 1; i >= 0; i--) {
      const layer = state.layers[i];
      let depth = 0;
      let hiddenByGroup = false;
      let cursor = layer.parentId;
      let hops = 0;
      while (cursor !== null && hops < maxHops) {
        const parent = byId.get(cursor);
        if (!parent) break;
        depth += 1;
        if (parent.collapsed) {
          hiddenByGroup = true;
        }
        cursor = parent.parentId;
        hops += 1;
      }
      depths.set(layer.id, Math.min(4, depth));
      if (!hiddenByGroup) {
        visible.push(layer);
      }
    }

    return { displayLayers: visible, layerDepths: depths };
  }, [state.layers]);

  useLayoutEffect(() => {
    if (renamingLayerId !== null && layerRenameInputRef.current) {
      layerRenameInputRef.current.focus();
      layerRenameInputRef.current.select();
    }
  }, [renamingLayerId]);

  useLayoutEffect(() => {
    const el = refInputRef.current;
    if (!el) return;
    const onFileChange = async () => {
      const f = el.files?.[0];
      if (!f) return;
      try {
        const buf = new Uint8Array(await f.arrayBuffer());
        session.addReferencePng(f.name.replace(/\.[^.]+$/, '') || 'Reference', buf);
      } catch (err) {
        onNotify?.(`Reference import failed: ${err instanceof Error ? err.message : String(err)}`);
      } finally {
        el.value = '';
      }
    };
    el.addEventListener('change', onFileChange);
    return () => el.removeEventListener('change', onFileChange);
  }, [onNotify, session]);

  const handleAddImageLayer = () => {
    try {
      const parentId =
        activeLayer?.kind === 'group' ? activeLayer.id : (activeLayer?.parentId ?? null);
      if (parentId !== null) {
        const parentGroup = state.layers.find((l) => l.id === parentId);
        if (parentGroup?.collapsed) {
          session.setLayerProps(parentId, { collapsed: false });
        }
      }
      session.addImageLayer(`Layer ${state.layers.length + 1}`, parentId);
    } catch (err) {
      onNotify?.(err instanceof Error ? err.message : String(err));
    }
  };

  const handleCreateTag = () => {
    try {
      const [from, to] = selectedFrameRange ?? [0, Math.max(0, state.frames.length - 1)];
      session.addFrameTag(
        tagName.trim() || 'Tag',
        Math.min(from, to),
        Math.max(from, to),
        tagDir,
        tagColor
      );
      setShowAddTagForm(false);
    } catch (err) {
      onNotify?.(err instanceof Error ? err.message : String(err));
    }
  };

  const handleLinkSelectedCels = () => {
    if (!activeLayer) return;
    const [a, b] = selectedFrameRange ?? [
      Math.max(0, state.activeFrame - 1),
      state.activeFrame,
    ];
    const start = Math.min(a, b);
    const end = Math.max(a, b);
    if (end <= start) {
      onNotify?.('Shift+click a range of 2+ frames to link cels');
      return;
    }
    const frames: number[] = [];
    for (let f = start; f <= end; f++) frames.push(f);
    try {
      session.linkCels(activeLayer.id, frames);
    } catch (err) {
      onNotify?.(err instanceof Error ? err.message : String(err));
    }
  };

  return (
    <section
      data-testid="timeline-dock"
      className="h-56 bg-zinc-950 border-t border-zinc-800/90 flex flex-col shrink-0 z-20 select-none"
    >
      <div className="h-9 bg-zinc-900/95 border-b border-zinc-800 px-2.5 flex items-center justify-between gap-2 text-xs shrink-0">
        <div className="flex items-center gap-1.5 shrink-0">
          <button
            type="button"
            data-testid="add-layer-btn"
            title="New Image Layer (Shift+N)"
            onClick={handleAddImageLayer}
            className="px-1.5 py-1 rounded bg-zinc-800 hover:bg-zinc-700 text-zinc-200 flex items-center gap-1 text-[11px]"
          >
            <Plus className="w-3 h-3" /> Layer
          </button>
          <button
            type="button"
            title="New Group Folder"
            onClick={() =>
              session.addGroupLayer(
                `Group ${state.layers.length + 1}`,
                activeLayer?.kind === 'group' ? activeLayer.id : (activeLayer?.parentId ?? null)
              )
            }
            className="p-1 rounded bg-zinc-800 hover:bg-zinc-700 text-zinc-300"
          >
            <FolderPlus className="w-3.5 h-3.5" />
          </button>
          <button
            type="button"
            title="New 8×8 Tilemap Layer"
            onClick={() => session.addTilemapLayer(`Tilemap ${state.layers.length + 1}`, 8, 8)}
            className="p-1 rounded bg-zinc-800 hover:bg-zinc-700 text-zinc-300"
          >
            <Grid className="w-3.5 h-3.5" />
          </button>
          <button
            type="button"
            title="Add Reference Image Layer (PNG)"
            onClick={() => refInputRef.current?.click()}
            className="p-1 rounded bg-zinc-800 hover:bg-zinc-700 text-zinc-300"
          >
            <ImagePlus className="w-3.5 h-3.5" />
          </button>
          <input ref={refInputRef} type="file" accept="image/png" className="hidden" />

          {activeLayer && (
            <>
              <div className="h-4 border-l border-zinc-800 mx-0.5" />
              <select
                aria-label="Layer Blend Mode"
                data-testid="layer-blend-select"
                value={activeLayer.blendMode}
                onChange={(e) =>
                  session.setLayerProps(activeLayer.id, {
                    blendMode: (e.currentTarget as HTMLSelectElement).value as BlendModeName,
                  })
                }
                className="bg-zinc-950 border border-zinc-800 rounded px-1.5 py-0.5 text-[11px] text-zinc-200"
              >
                {ALL_BLEND_MODES.map((bm) => (
                  <option key={bm} value={bm}>
                    {bm}
                  </option>
                ))}
              </select>
              <label className="flex items-center gap-1 text-[11px] text-zinc-400">
                Op
                <input
                  type="range"
                  min={0}
                  max={255}
                  value={activeLayer.opacity}
                  onChange={(e) =>
                    session.setLayerProps(activeLayer.id, {
                      opacity: Number((e.currentTarget as HTMLInputElement).value),
                    })
                  }
                  className="w-14 accent-indigo-500"
                />
                <span className="w-8 font-mono tabular-nums text-[10px] text-zinc-300">
                  {Math.round((activeLayer.opacity / 255) * 100)}%
                </span>
              </label>

              <button
                type="button"
                title="Move Layer Up"
                disabled={activeLayerIndex < 0 || activeLayerIndex >= state.layers.length - 1}
                onClick={() => {
                  try {
                    session.moveLayer(activeLayer.id, activeLayerIndex + 1);
                  } catch (err) {
                    onNotify?.(err instanceof Error ? err.message : String(err));
                  }
                }}
                className="p-1 rounded hover:bg-zinc-800 text-zinc-400 hover:text-zinc-200 disabled:opacity-30"
              >
                <ChevronUp className="w-3 h-3" />
              </button>
              <button
                type="button"
                title="Move Layer Down"
                disabled={activeLayerIndex <= 0}
                onClick={() => {
                  try {
                    session.moveLayer(activeLayer.id, activeLayerIndex - 1);
                  } catch (err) {
                    onNotify?.(err instanceof Error ? err.message : String(err));
                  }
                }}
                className="p-1 rounded hover:bg-zinc-800 text-zinc-400 hover:text-zinc-200 disabled:opacity-30"
              >
                <ChevronDown className="w-3 h-3" />
              </button>
              <button
                type="button"
                title="Duplicate Active Layer"
                onClick={() => {
                  try {
                    session.duplicateLayer(activeLayer.id);
                  } catch (err) {
                    onNotify?.(err instanceof Error ? err.message : String(err));
                  }
                }}
                className="p-1 rounded hover:bg-zinc-800 text-zinc-400 hover:text-zinc-200"
              >
                <Copy className="w-3 h-3" />
              </button>
              <button
                type="button"
                title="Merge Layer Down"
                onClick={() => {
                  try {
                    session.mergeLayerDown(activeLayer.id);
                  } catch (err) {
                    onNotify?.(err instanceof Error ? err.message : String(err));
                  }
                }}
                className="p-1 rounded hover:bg-zinc-800 text-zinc-400 hover:text-zinc-200"
              >
                <Merge className="w-3 h-3" />
              </button>
              {state.layers.length > 1 && (
                <button
                  type="button"
                  title="Delete Active Layer"
                  onClick={() => {
                    try {
                      session.deleteLayer(activeLayer.id);
                    } catch (err) {
                      onNotify?.(err instanceof Error ? err.message : String(err));
                    }
                  }}
                  className="p-1 rounded hover:bg-red-950 text-zinc-400 hover:text-red-300"
                >
                  <Trash2 className="w-3 h-3" />
                </button>
              )}
            </>
          )}
        </div>

        <div className="flex items-center gap-1.5 shrink-0">
          <button
            type="button"
            title="First Frame"
            onClick={() => session.setActiveFrame(0)}
            className="p-1 rounded bg-zinc-800 hover:bg-zinc-700 text-zinc-200"
          >
            <SkipBack className="w-3.5 h-3.5" />
          </button>
          <button
            type="button"
            data-testid="timeline-play-btn"
            title="Play / Pause Animation (Enter)"
            onClick={onTogglePlay}
            className={`px-2.5 py-1 rounded font-medium flex items-center gap-1 ${
              isPlaying
                ? 'bg-amber-500 text-zinc-950'
                : 'bg-indigo-600 hover:bg-indigo-500 text-white'
            }`}
          >
            {isPlaying ? <Pause className="w-3.5 h-3.5" /> : <Play className="w-3.5 h-3.5" />}
            <span className="text-[11px]">{isPlaying ? 'Pause' : 'Play'}</span>
          </button>
          <button
            type="button"
            title="Last Frame"
            onClick={() => session.setActiveFrame(Math.max(0, state.frames.length - 1))}
            className="p-1 rounded bg-zinc-800 hover:bg-zinc-700 text-zinc-200"
          >
            <SkipForward className="w-3.5 h-3.5" />
          </button>

          <div className="h-4 border-l border-zinc-800 mx-0.5" />

          <button
            type="button"
            data-testid="add-frame-btn"
            title="Add Frame (Alt+N)"
            onClick={() => {
              const idx = session.addFrame(activeFrameObj?.durationMs ?? 100);
              session.setActiveFrame(idx);
            }}
            className="px-2 py-1 rounded bg-zinc-800 hover:bg-zinc-700 text-zinc-200 flex items-center gap-1 text-[11px]"
          >
            <Plus className="w-3 h-3" /> Frame
          </button>
          <button
            type="button"
            title="Duplicate Current Frame"
            onClick={() => {
              const idx = session.duplicateFrame(state.activeFrame);
              session.setActiveFrame(idx);
            }}
            className="px-1.5 py-1 rounded bg-zinc-800 hover:bg-zinc-700 text-zinc-300 text-[11px]"
          >
            Dup
          </button>
          {state.frames.length > 1 && (
            <button
              type="button"
              title="Delete Current Frame"
              onClick={() => session.deleteFrame(state.activeFrame)}
              className="p-1 rounded bg-zinc-800 hover:bg-red-950 text-zinc-400 hover:text-red-300"
            >
              <Trash2 className="w-3 h-3" />
            </button>
          )}

          {activeFrameObj && (
            <label className="flex items-center gap-1 text-[11px] text-zinc-400 ml-1">
              <input
                type="number"
                min={10}
                max={60000}
                step={10}
                value={activeFrameObj.durationMs}
                onChange={(e) =>
                  session.setFrameDuration(
                    state.activeFrame,
                    Math.max(10, Number((e.currentTarget as HTMLInputElement).value) || 100)
                  )
                }
                className="w-14 bg-zinc-950 border border-zinc-800 rounded px-1 py-0.5 text-right font-mono text-zinc-200"
              />
              ms
            </label>
          )}
        </div>

        <div className="flex items-center gap-1.5 shrink-0 relative">
          <button
            type="button"
            title="Link Selected Frame Cels (Shift+Click frames to select range)"
            onClick={handleLinkSelectedCels}
            className="px-1.5 py-1 rounded bg-zinc-800 hover:bg-zinc-700 text-zinc-300 flex items-center gap-1 text-[11px]"
          >
            <Link2 className="w-3 h-3" /> Link
          </button>
          <button
            type="button"
            title="Unlink Active Cel into Independent Copy"
            onClick={() => {
              if (!activeLayer) return;
              try {
                session.unlinkCel(activeLayer.id, state.activeFrame);
              } catch (err) {
                onNotify?.(err instanceof Error ? err.message : String(err));
              }
            }}
            className="p-1 rounded bg-zinc-800 hover:bg-zinc-700 text-zinc-300"
          >
            <Unlink className="w-3 h-3" />
          </button>

          <button
            type="button"
            data-testid="open-add-tag-btn"
            onClick={() => setShowAddTagForm((v) => !v)}
            className="px-1.5 py-1 rounded bg-zinc-800 hover:bg-zinc-700 text-zinc-200 flex items-center gap-1 text-[11px]"
          >
            <Tag className="w-3 h-3 text-indigo-400" /> +Tag
          </button>

          <button
            type="button"
            data-testid="toggle-onion-skin-btn"
            onClick={() =>
              session.setOnionSkin(
                !state.onionSkin.enabled,
                state.onionSkin.prevFrames,
                state.onionSkin.nextFrames,
                state.onionSkin.baseOpacity,
                state.onionSkin.tintMode === 'RedBlue',
                state.onionSkin.inFront
              )
            }
            onContextMenu={(e) => {
              e.preventDefault();
              setShowOnionPopover((v) => !v);
            }}
            title="Toggle Onion Skin (F) — Right-click for settings"
            className={`px-2 py-1 rounded border flex items-center gap-1 text-[11px] ${
              state.onionSkin.enabled
                ? 'bg-rose-500/20 border-rose-500/50 text-rose-200'
                : 'bg-zinc-950 border-zinc-800 text-zinc-400 hover:text-zinc-200'
            }`}
          >
            <Layers className="w-3 h-3" /> Onion
          </button>

          {showAddTagForm && (
            <div className="absolute right-0 bottom-full mb-2 w-64 p-2.5 rounded-lg bg-zinc-900 border border-zinc-700 shadow-2xl flex flex-col gap-2 z-50">
              <div className="text-xs font-semibold text-zinc-100">Create Frame Tag</div>
              <input
                type="text"
                data-testid="new-tag-name-input"
                value={tagName}
                onChange={(e) => setTagName((e.currentTarget as HTMLInputElement).value)}
                placeholder="Tag name (e.g. Run)"
                className="bg-zinc-950 border border-zinc-700 rounded px-2 py-1 text-xs text-zinc-100"
              />
              <div className="flex items-center gap-1.5">
                <select
                  value={tagDir}
                  onChange={(e) =>
                    setTagDir(
                      (e.currentTarget as HTMLSelectElement).value as
                        | 'Forward'
                        | 'Reverse'
                        | 'PingPong'
                    )
                  }
                  className="flex-1 bg-zinc-950 border border-zinc-700 rounded px-1.5 py-1 text-xs text-zinc-200"
                >
                  <option value="Forward">Forward</option>
                  <option value="Reverse">Reverse</option>
                  <option value="PingPong">Ping-Pong</option>
                </select>
                <input
                  type="color"
                  value={tagColor}
                  onChange={(e) => setTagColor((e.currentTarget as HTMLInputElement).value)}
                  className="w-8 h-7 rounded bg-zinc-950 border border-zinc-700 cursor-pointer"
                />
              </div>
              <div className="flex justify-end gap-1.5">
                <button
                  type="button"
                  onClick={() => setShowAddTagForm(false)}
                  className="px-2 py-1 rounded bg-zinc-800 text-zinc-300 text-xs"
                >
                  Cancel
                </button>
                <button
                  type="button"
                  data-testid="confirm-add-tag-btn"
                  onClick={handleCreateTag}
                  className="px-2.5 py-1 rounded bg-indigo-600 hover:bg-indigo-500 text-white text-xs font-medium"
                >
                  Add Tag
                </button>
              </div>
            </div>
          )}

          {showOnionPopover && (
            <div className="absolute right-0 bottom-full mb-2 w-60 p-2.5 rounded-lg bg-zinc-900 border border-zinc-700 shadow-2xl flex flex-col gap-2 z-50">
              <div className="text-xs font-semibold text-zinc-100">Onion Skin Settings</div>
              <div className="grid grid-cols-2 gap-2 text-[11px]">
                <label className="flex flex-col gap-0.5 text-zinc-400">
                  Prev Frames
                  <input
                    type="number"
                    min={0}
                    max={8}
                    value={state.onionSkin.prevFrames}
                    onChange={(e) =>
                      session.setOnionSkin(
                        state.onionSkin.enabled,
                        Number((e.currentTarget as HTMLInputElement).value) || 0,
                        state.onionSkin.nextFrames,
                        state.onionSkin.baseOpacity,
                        state.onionSkin.tintMode === 'RedBlue',
                        state.onionSkin.inFront
                      )
                    }
                    className="bg-zinc-950 border border-zinc-700 rounded px-1.5 py-0.5 text-zinc-100"
                  />
                </label>
                <label className="flex flex-col gap-0.5 text-zinc-400">
                  Next Frames
                  <input
                    type="number"
                    min={0}
                    max={8}
                    value={state.onionSkin.nextFrames}
                    onChange={(e) =>
                      session.setOnionSkin(
                        state.onionSkin.enabled,
                        state.onionSkin.prevFrames,
                        Number((e.currentTarget as HTMLInputElement).value) || 0,
                        state.onionSkin.baseOpacity,
                        state.onionSkin.tintMode === 'RedBlue',
                        state.onionSkin.inFront
                      )
                    }
                    className="bg-zinc-950 border border-zinc-700 rounded px-1.5 py-0.5 text-zinc-100"
                  />
                </label>
              </div>
              <label className="flex items-center gap-1.5 text-[11px] text-zinc-300">
                <input
                  type="checkbox"
                  checked={state.onionSkin.tintMode === 'RedBlue'}
                  onChange={(e) =>
                    session.setOnionSkin(
                      state.onionSkin.enabled,
                      state.onionSkin.prevFrames,
                      state.onionSkin.nextFrames,
                      state.onionSkin.baseOpacity,
                      (e.currentTarget as HTMLInputElement).checked,
                      state.onionSkin.inFront
                    )
                  }
                />
                Red / Blue Tint
              </label>
            </div>
          )}
        </div>
      </div>

      <div className="flex-1 min-h-0 flex overflow-hidden">
        <div className="w-60 border-r border-zinc-800 flex flex-col shrink-0 bg-zinc-950">
          <div className="h-7 border-b border-zinc-800/80 px-2.5 flex items-center justify-between text-[10px] uppercase tracking-wider text-zinc-500 font-semibold shrink-0">
            <span>Layers ({state.layers.length})</span>
            <button
              type="button"
              onClick={() => {
                try {
                  session.flattenLayers();
                } catch (err) {
                  onNotify?.(err instanceof Error ? err.message : String(err));
                }
              }}
              className="text-[10px] text-zinc-400 hover:text-zinc-200 normal-case"
            >
              Flatten
            </button>
          </div>
          <div className="flex-1 overflow-y-auto">
            {displayLayers.map((layer) => {
              const isSelected = layer.id === state.activeLayerId;
              const depth = layerDepths.get(layer.id) ?? 0;
              return (
                <div
                  key={layer.id}
                  data-testid={`layer-row-${layer.id}`}
                  onClick={() => session.setActiveLayer(layer.id)}
                  onDoubleClick={() => {
                    setRenamingLayerId(layer.id);
                    setLayerNameDraft(layer.name);
                  }}
                  className={`h-7 px-2 border-b border-zinc-900 flex items-center gap-1.5 text-xs cursor-pointer ${
                    isSelected
                      ? 'bg-indigo-600/20 text-zinc-100'
                      : 'text-zinc-400 hover:bg-zinc-900/70 hover:text-zinc-200'
                  }`}
                  style={{ paddingLeft: `${0.5 + depth * 0.85}rem` }}
                >
                  <button
                    type="button"
                    aria-label={`Toggle visibility for ${layer.name}`}
                    onClick={(e) => {
                      e.stopPropagation();
                      session.setLayerProps(layer.id, { visible: !layer.visible });
                    }}
                    className="text-zinc-400 hover:text-zinc-100"
                  >
                    {layer.visible ? (
                      <Eye className="w-3.5 h-3.5" />
                    ) : (
                      <EyeOff className="w-3.5 h-3.5 text-zinc-600" />
                    )}
                  </button>

                  <button
                    type="button"
                    aria-label={`Toggle lock for ${layer.name}`}
                    onClick={(e) => {
                      e.stopPropagation();
                      session.setLayerProps(layer.id, { locked: !layer.locked });
                    }}
                    className="text-zinc-500 hover:text-zinc-200"
                  >
                    {layer.locked ? (
                      <Lock className="w-3 h-3 text-amber-400" />
                    ) : (
                      <Unlock className="w-3 h-3 opacity-50" />
                    )}
                  </button>

                  {layer.kind === 'group' && (
                    <button
                      type="button"
                      onClick={(e) => {
                        e.stopPropagation();
                        session.setLayerProps(layer.id, { collapsed: !layer.collapsed });
                      }}
                    >
                      {layer.collapsed ? (
                        <ChevronRight className="w-3 h-3" />
                      ) : (
                        <ChevronDown className="w-3 h-3" />
                      )}
                    </button>
                  )}

                  {renamingLayerId === layer.id ? (
                    <input
                      ref={layerRenameInputRef}
                      value={layerNameDraft}
                      onClick={(e) => e.stopPropagation()}
                      onDoubleClick={(e) => e.stopPropagation()}
                      onChange={(e) =>
                        setLayerNameDraft((e.currentTarget as HTMLInputElement).value)
                      }
                      onBlur={() => {
                        if (layerNameDraft.trim()) {
                          session.setLayerProps(layer.id, { name: layerNameDraft.trim() });
                        }
                        setRenamingLayerId(null);
                      }}
                      onKeyDown={(e) => {
                        if (e.key === 'Enter') {
                          if (layerNameDraft.trim()) {
                            session.setLayerProps(layer.id, { name: layerNameDraft.trim() });
                          }
                          setRenamingLayerId(null);
                        } else if (e.key === 'Escape') {
                          e.stopPropagation();
                          setRenamingLayerId(null);
                        }
                      }}
                      className="flex-1 min-w-0 bg-zinc-950 border border-indigo-500 rounded px-1 text-xs text-zinc-100 outline-none"
                    />
                  ) : (
                    <span className="truncate flex-1 font-medium">{layer.name}</span>
                  )}

                  {layer.kind !== 'image' && (
                    <span className="text-[9px] uppercase px-1 rounded bg-zinc-800 text-zinc-400">
                      {layer.kind === 'tilemap' ? 'TILE' : layer.kind}
                    </span>
                  )}
                </div>
              );
            })}
          </div>
        </div>

        <div className="flex-1 min-w-0 overflow-auto bg-zinc-950">
          <div className="inline-block min-w-full">
            <div className="h-7 border-b border-zinc-800/80 flex items-center sticky top-0 bg-zinc-950 z-10">
              {state.frames.map((frame) => {
                const isActive = frame.index === state.activeFrame;
                const tag = state.tags.find(
                  (t) => frame.index >= t.from && frame.index <= t.to
                );
                const inRange =
                  selectedFrameRange !== null &&
                  frame.index >= Math.min(selectedFrameRange[0], selectedFrameRange[1]) &&
                  frame.index <= Math.max(selectedFrameRange[0], selectedFrameRange[1]);

                return (
                  <div
                    key={frame.index}
                    data-testid={`frame-header-${frame.index}`}
                    onClick={(e) => {
                      if (e.shiftKey) {
                        setSelectedFrameRange([state.activeFrame, frame.index]);
                      } else {
                        setSelectedFrameRange(null);
                      }
                      session.setActiveFrame(frame.index);
                    }}
                    className={`w-10 h-full border-r border-zinc-800/80 flex flex-col items-center justify-center cursor-pointer relative shrink-0 ${
                      isActive
                        ? 'bg-indigo-600/30 text-white font-semibold'
                        : inRange
                          ? 'bg-indigo-500/15 text-indigo-200'
                          : 'text-zinc-400 hover:bg-zinc-900'
                    }`}
                  >
                    {tag && (
                      <div
                        title={`Tag: ${tag.name} (${tag.direction}) — Double-click to remove`}
                        onDoubleClick={(e) => {
                          e.stopPropagation();
                          session.removeFrameTag(tag.id);
                        }}
                        className="absolute top-0 left-0 right-0 h-1.5 flex items-center justify-center"
                        style={{ backgroundColor: tag.color }}
                      />
                    )}
                    <span className="text-[11px] font-mono tabular-nums mt-0.5">
                      {frame.index + 1}
                    </span>
                  </div>
                );
              })}

              <div className="flex items-center gap-1 px-2">
                {state.tags.map((tag) => (
                  <span
                    key={tag.id}
                    data-testid={`tag-pill-${tag.name}`}
                    className="inline-flex items-center gap-1 px-1.5 py-0.5 rounded text-[10px] font-medium text-white"
                    style={{ backgroundColor: `${tag.color}CC` }}
                  >
                    {tag.name} ({tag.from + 1}–{tag.to + 1})
                    <button
                      type="button"
                      aria-label={`Remove tag ${tag.name}`}
                      onClick={() => session.removeFrameTag(tag.id)}
                      className="hover:text-zinc-950 font-bold"
                    >
                      ×
                    </button>
                  </span>
                ))}
              </div>
            </div>

            {displayLayers.map((layer) => (
              <div key={layer.id} className="h-7 border-b border-zinc-900 flex items-center">
                {state.frames.map((frame) => {
                  const cel = layer.cels[frame.index];
                  const isCellActive =
                    layer.id === state.activeLayerId && frame.index === state.activeFrame;
                  const isLinked = cel?.kind === 'linked';
                  const hasPixels = cel?.nonEmpty ?? false;

                  return (
                    <button
                      key={frame.index}
                      type="button"
                      data-testid={`cel-${layer.id}-${frame.index}`}
                      onClick={(e) => {
                        if (e.shiftKey) {
                          setSelectedFrameRange([state.activeFrame, frame.index]);
                        } else {
                          setSelectedFrameRange(null);
                        }
                        session.setActiveLayer(layer.id);
                        session.setActiveFrame(frame.index);
                      }}
                      onContextMenu={(e) => {
                        e.preventDefault();
                        try {
                          session.clearCel(layer.id, frame.index);
                        } catch (err) {
                          onNotify?.(err instanceof Error ? err.message : String(err));
                        }
                      }}
                      title={`Layer "${layer.name}", Frame ${frame.index + 1} (${cel?.kind ?? 'empty'}) — Right-click to clear cel`}
                      className={`w-10 h-full border-r border-zinc-900 flex items-center justify-center relative shrink-0 transition-colors ${
                        isCellActive
                          ? 'bg-indigo-600/30 ring-1 ring-inset ring-indigo-400'
                          : 'hover:bg-zinc-900/80'
                      }`}
                    >
                      {isLinked ? (
                        <div className="w-full flex items-center justify-center">
                          <div className="h-0.5 w-full bg-cyan-400/75" />
                          <div className="w-2 h-2 rounded-full bg-cyan-300 shrink-0 -ml-5" />
                        </div>
                      ) : hasPixels ? (
                        <span className="w-2.5 h-2.5 rounded-full bg-indigo-400" />
                      ) : (
                        <span className="w-1.5 h-1.5 rounded-full border border-zinc-700" />
                      )}
                    </button>
                  );
                })}
              </div>
            ))}
          </div>
        </div>
      </div>
    </section>
  );
};
