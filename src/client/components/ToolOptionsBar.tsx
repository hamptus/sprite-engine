import type { FC } from 'hono/jsx/dom';
import {
  Check,
  FlipHorizontal2,
  FlipVertical2,
  Grid,
  Magnet,
  RotateCw,
  Sparkles,
  Stamp,
  X,
} from './icons';
import type {
  BrushShape,
  DitherMatrix,
  EngineState,
  GradientKind,
  InkMode,
  SelectionMode,
  TiledModeId,
  ToolSettings,
} from '../wasm/engineClient';

interface ToolOptionsBarProps {
  settings: ToolSettings;
  state: EngineState;
  onUpdateSettings: (patch: Partial<ToolSettings>) => void;
  onSetSymmetry: (h: boolean, v: boolean, diag: boolean, xAxis: number, yAxis: number) => void;
  onSetTiledMode: (mode: TiledModeId) => void;
  onSetGrid: (grid: EngineState['grid']) => void;
  onSelectAll: () => void;
  onDeselect: () => void;
  onInvertSelection: () => void;
  onModifySelection: (op: 'expand' | 'contract' | 'border') => void;
  onCaptureBrush: () => void;
  onClearBrush: () => void;
  onUpdateFloating: (
    x: number,
    y: number,
    sx: number,
    sy: number,
    angleDeg: number,
    algo: 'rotsprite' | 'nearest'
  ) => void;
  onCommitFloating: () => void;
  onCancelFloating: () => void;
}

export const ToolOptionsBar: FC<ToolOptionsBarProps> = ({
  settings,
  state,
  onUpdateSettings,
  onSetSymmetry,
  onSetTiledMode,
  onSetGrid,
  onSelectAll,
  onDeselect,
  onInvertSelection,
  onModifySelection,
  onCaptureBrush,
  onClearBrush,
  onUpdateFloating,
  onCommitFloating,
  onCancelFloating,
}) => {
  const isBrushTool = [
    'pencil',
    'eraser',
    'color_replacer',
    'shading',
    'spray',
    'jumble',
    'blur',
    'line',
    'curve',
    'rect',
    'filled_rect',
    'ellipse',
    'filled_ellipse',
  ].includes(settings.tool);

  const isSelectTool = ['select_rect', 'select_ellipse', 'select_lasso', 'magic_wand'].includes(
    settings.tool
  );

  const fl = state.floating;

  return (
    <div className="h-9 bg-zinc-900/95 border-b border-zinc-800 px-3 flex items-center justify-between gap-3 overflow-x-auto text-xs shrink-0 z-20">
      <div className="flex items-center gap-2.5 shrink-0">
        <span className="text-[11px] font-semibold uppercase tracking-wider text-indigo-400 bg-indigo-500/10 border border-indigo-500/20 px-2 py-0.5 rounded">
          {settings.tool.replace('_', ' ')}
        </span>

        {fl && (
          <div className="flex items-center gap-1.5 bg-indigo-950/60 border border-indigo-500/40 px-2 py-0.5 rounded-md">
            <span className="text-[11px] font-medium text-indigo-200">Floating:</span>
            <label className="flex items-center gap-1 text-[11px] text-zinc-300">
              Angle
              <input
                type="number"
                data-testid="floating-angle-input"
                value={Math.round(fl.angleDeg)}
                step={5}
                onChange={(e) =>
                  onUpdateFloating(
                    fl.x,
                    fl.y,
                    fl.scaleX,
                    fl.scaleY,
                    Number((e.currentTarget as HTMLInputElement).value) || 0,
                    fl.algorithm === 'Nearest' ? 'nearest' : 'rotsprite'
                  )
                }
                className="w-14 bg-zinc-950 border border-zinc-700 rounded px-1 py-0.5 text-right font-mono"
              />
              °
            </label>
            <button
              type="button"
              onClick={() =>
                onUpdateFloating(
                  fl.x,
                  fl.y,
                  fl.scaleX,
                  fl.scaleY,
                  fl.angleDeg + 15,
                  fl.algorithm === 'Nearest' ? 'nearest' : 'rotsprite'
                )
              }
              title="Rotate +15°"
              className="px-1.5 py-0.5 rounded bg-zinc-800 hover:bg-zinc-700 text-zinc-200 flex items-center gap-0.5"
            >
              <RotateCw className="w-3 h-3" /> +15°
            </button>
            <select
              value={fl.algorithm === 'Nearest' ? 'nearest' : 'rotsprite'}
              onChange={(e) =>
                onUpdateFloating(
                  fl.x,
                  fl.y,
                  fl.scaleX,
                  fl.scaleY,
                  fl.angleDeg,
                  (e.currentTarget as HTMLSelectElement).value as 'rotsprite' | 'nearest'
                )
              }
              className="bg-zinc-950 border border-zinc-700 rounded px-1.5 py-0.5 text-[11px] text-zinc-200"
            >
              <option value="rotsprite">RotSprite</option>
              <option value="nearest">Nearest</option>
            </select>
            <button
              type="button"
              data-testid="commit-floating-btn"
              onClick={onCommitFloating}
              className="px-2 py-0.5 rounded bg-emerald-600 hover:bg-emerald-500 text-white font-medium flex items-center gap-1"
            >
              <Check className="w-3 h-3" /> Commit
            </button>
            <button
              type="button"
              onClick={onCancelFloating}
              className="px-1.5 py-0.5 rounded bg-zinc-800 hover:bg-zinc-700 text-zinc-300 flex items-center"
            >
              <X className="w-3 h-3" />
            </button>
          </div>
        )}

        {isBrushTool && (
          <>
            <div className="flex items-center gap-1">
              <span className="text-zinc-400">Size</span>
              <button
                type="button"
                onClick={() =>
                  onUpdateSettings({ brushSize: Math.max(1, settings.brushSize - 1) })
                }
                className="w-5 h-5 rounded bg-zinc-800 hover:bg-zinc-700 text-zinc-200 flex items-center justify-center"
              >
                -
              </button>
              <input
                type="number"
                min={1}
                max={64}
                data-testid="brush-size-input"
                value={settings.brushSize}
                onChange={(e) =>
                  onUpdateSettings({
                    brushSize: Math.max(
                      1,
                      Math.min(64, Number((e.currentTarget as HTMLInputElement).value) || 1)
                    ),
                  })
                }
                className="w-11 bg-zinc-950 border border-zinc-800 rounded px-1 py-0.5 text-center font-mono tabular-nums text-zinc-100"
              />
              <button
                type="button"
                onClick={() =>
                  onUpdateSettings({ brushSize: Math.min(64, settings.brushSize + 1) })
                }
                className="w-5 h-5 rounded bg-zinc-800 hover:bg-zinc-700 text-zinc-200 flex items-center justify-center"
              >
                +
              </button>
            </div>

            <select
              aria-label="Brush Shape"
              value={settings.brushShape}
              onChange={(e) =>
                onUpdateSettings({
                  brushShape: (e.currentTarget as HTMLSelectElement).value as BrushShape,
                })
              }
              className="bg-zinc-950 border border-zinc-800 rounded px-1.5 py-0.5 text-zinc-200"
            >
              <option value="Square">Square</option>
              <option value="Circle">Circle</option>
              <option value="SlashForward">Slash /</option>
              <option value="SlashBack">Slash \</option>
            </select>

            {settings.tool === 'pencil' && (
              <button
                type="button"
                data-testid="toggle-pixel-perfect"
                onClick={() => onUpdateSettings({ pixelPerfect: !settings.pixelPerfect })}
                className={`px-2 py-0.5 rounded border flex items-center gap-1 transition-colors ${
                  settings.pixelPerfect
                    ? 'bg-indigo-500/20 border-indigo-500/50 text-indigo-200'
                    : 'bg-zinc-950 border-zinc-800 text-zinc-400 hover:text-zinc-200'
                }`}
              >
                <Sparkles className="w-3 h-3" />
                <span>Pixel-Perfect</span>
              </button>
            )}

            <div className="flex items-center gap-1">
              <span className="text-zinc-400">Ink</span>
              <select
                aria-label="Ink Mode"
                value={settings.ink}
                onChange={(e) =>
                  onUpdateSettings({
                    ink: (e.currentTarget as HTMLSelectElement).value as InkMode,
                  })
                }
                className="bg-zinc-950 border border-zinc-800 rounded px-1.5 py-0.5 text-zinc-200"
              >
                <option value="Simple">Simple Ink</option>
                <option value="AlphaCompositing">Alpha Blend</option>
                <option value="LockAlpha">Lock Alpha</option>
                <option value="Shading">Shading Ramp</option>
                <option value="ColorReplacer">Color Replacer (Pri→Sec)</option>
                <option value="CopyColorAlpha">Copy RGBA</option>
              </select>
            </div>

            {state.hasCustomStamp && (
              <button
                type="button"
                onClick={onClearBrush}
                className="px-2 py-0.5 rounded bg-amber-500/15 border border-amber-500/40 text-amber-200 flex items-center gap-1"
              >
                <Stamp className="w-3 h-3" /> Custom Stamp ×
              </button>
            )}
          </>
        )}

        {(settings.tool === 'bucket' || settings.tool === 'magic_wand') && (
          <>
            <label className="flex items-center gap-1 text-zinc-300">
              Tolerance
              <input
                type="number"
                min={0}
                max={255}
                value={settings.tolerance}
                onChange={(e) =>
                  onUpdateSettings({
                    tolerance: Math.max(
                      0,
                      Math.min(255, Number((e.currentTarget as HTMLInputElement).value) || 0)
                    ),
                  })
                }
                className="w-12 bg-zinc-950 border border-zinc-800 rounded px-1 py-0.5 text-center font-mono"
              />
            </label>
            <button
              type="button"
              onClick={() => onUpdateSettings({ contiguous: !settings.contiguous })}
              className={`px-2 py-0.5 rounded border ${
                settings.contiguous
                  ? 'bg-indigo-500/20 border-indigo-500/50 text-indigo-200'
                  : 'bg-zinc-950 border-zinc-800 text-zinc-400'
              }`}
            >
              Contiguous
            </button>
            <button
              type="button"
              onClick={() => onUpdateSettings({ sampleAllLayers: !settings.sampleAllLayers })}
              className={`px-2 py-0.5 rounded border ${
                settings.sampleAllLayers
                  ? 'bg-indigo-500/20 border-indigo-500/50 text-indigo-200'
                  : 'bg-zinc-950 border-zinc-800 text-zinc-400'
              }`}
            >
              All Layers
            </button>
            {settings.tool === 'bucket' && (
              <button
                type="button"
                onClick={() => onUpdateSettings({ stopAtGrid: !settings.stopAtGrid })}
                className={`px-2 py-0.5 rounded border ${
                  settings.stopAtGrid
                    ? 'bg-indigo-500/20 border-indigo-500/50 text-indigo-200'
                    : 'bg-zinc-950 border-zinc-800 text-zinc-400'
                }`}
              >
                Stop at Grid
              </button>
            )}
          </>
        )}

        {settings.tool === 'gradient' && (
          <>
            <select
              value={settings.gradientKind}
              onChange={(e) =>
                onUpdateSettings({
                  gradientKind: (e.currentTarget as HTMLSelectElement).value as GradientKind,
                })
              }
              className="bg-zinc-950 border border-zinc-800 rounded px-1.5 py-0.5 text-zinc-200"
            >
              <option value="Linear">Linear Gradient</option>
              <option value="Radial">Radial Gradient</option>
            </select>
            <select
              value={settings.dither}
              onChange={(e) =>
                onUpdateSettings({
                  dither: (e.currentTarget as HTMLSelectElement).value as DitherMatrix,
                })
              }
              className="bg-zinc-950 border border-zinc-800 rounded px-1.5 py-0.5 text-zinc-200"
            >
              <option value="None">No Dither</option>
              <option value="Bayer2x2">Bayer 2×2</option>
              <option value="Bayer4x4">Bayer 4×4</option>
              <option value="Bayer8x8">Bayer 8×8</option>
              <option value="Checkerboard">Checkerboard 50%</option>
            </select>
          </>
        )}

        {isSelectTool && (
          <>
            <div className="flex items-center rounded border border-zinc-800 overflow-hidden">
              {(['Replace', 'Add', 'Subtract', 'Intersect'] as SelectionMode[]).map((mode) => (
                <button
                  key={mode}
                  type="button"
                  onClick={() => onUpdateSettings({ selectionMode: mode })}
                  className={`px-2 py-0.5 text-[11px] ${
                    settings.selectionMode === mode
                      ? 'bg-indigo-600 text-white'
                      : 'bg-zinc-950 text-zinc-400 hover:text-zinc-200'
                  }`}
                >
                  {mode}
                </button>
              ))}
            </div>
            <button
              type="button"
              onClick={onSelectAll}
              className="px-1.5 py-0.5 rounded bg-zinc-800 hover:bg-zinc-700 text-zinc-200"
            >
              All
            </button>
            {state.selection.active && (
              <>
                <button
                  type="button"
                  onClick={onDeselect}
                  className="px-1.5 py-0.5 rounded bg-zinc-800 hover:bg-zinc-700 text-zinc-200"
                >
                  None
                </button>
                <button
                  type="button"
                  onClick={onInvertSelection}
                  className="px-1.5 py-0.5 rounded bg-zinc-800 hover:bg-zinc-700 text-zinc-200"
                >
                  Invert
                </button>
                <button
                  type="button"
                  onClick={() => onModifySelection('expand')}
                  className="px-1.5 py-0.5 rounded bg-zinc-800 hover:bg-zinc-700 text-zinc-200"
                >
                  +1px
                </button>
                <button
                  type="button"
                  onClick={() => onModifySelection('border')}
                  className="px-1.5 py-0.5 rounded bg-zinc-800 hover:bg-zinc-700 text-zinc-200"
                >
                  Border
                </button>
                <button
                  type="button"
                  onClick={onCaptureBrush}
                  className="px-1.5 py-0.5 rounded bg-indigo-600/30 border border-indigo-500/40 text-indigo-200"
                >
                  → Brush
                </button>
              </>
            )}
          </>
        )}

        {settings.tool === 'tile_paint' && (
          <div className="flex items-center gap-1.5">
            <span className="text-zinc-400">Tile #</span>
            <input
              type="number"
              min={0}
              max={1024}
              value={settings.tileIndex}
              onChange={(e) =>
                onUpdateSettings({
                  tileIndex: Math.max(0, Number((e.currentTarget as HTMLInputElement).value) || 0),
                })
              }
              className="w-12 bg-zinc-950 border border-zinc-800 rounded px-1 py-0.5 text-center font-mono"
            />
            <button
              type="button"
              onClick={() => onUpdateSettings({ tileFlipX: !settings.tileFlipX })}
              className={`px-1.5 py-0.5 rounded border ${
                settings.tileFlipX
                  ? 'bg-indigo-500/20 border-indigo-500/50 text-indigo-200'
                  : 'bg-zinc-950 border-zinc-800 text-zinc-400'
              }`}
            >
              Flip X
            </button>
            <button
              type="button"
              onClick={() => onUpdateSettings({ tileFlipY: !settings.tileFlipY })}
              className={`px-1.5 py-0.5 rounded border ${
                settings.tileFlipY
                  ? 'bg-indigo-500/20 border-indigo-500/50 text-indigo-200'
                  : 'bg-zinc-950 border-zinc-800 text-zinc-400'
              }`}
            >
              Flip Y
            </button>
          </div>
        )}
      </div>

      <div className="flex items-center gap-2 shrink-0">
        <div className="flex items-center gap-0.5 bg-zinc-950 border border-zinc-800 rounded p-0.5">
          <button
            type="button"
            data-testid="toggle-symmetry-h"
            title="Horizontal Mirror Symmetry"
            onClick={() =>
              onSetSymmetry(
                !state.symmetry.horizontal,
                state.symmetry.vertical,
                state.symmetry.diagonal,
                state.symmetry.xAxis,
                state.symmetry.yAxis
              )
            }
            className={`px-1.5 py-0.5 rounded flex items-center gap-1 ${
              state.symmetry.horizontal
                ? 'bg-cyan-500/25 text-cyan-200'
                : 'text-zinc-400 hover:text-zinc-200'
            }`}
          >
            <FlipHorizontal2 className="w-3 h-3" /> H
          </button>
          <button
            type="button"
            data-testid="toggle-symmetry-v"
            title="Vertical Mirror Symmetry"
            onClick={() =>
              onSetSymmetry(
                state.symmetry.horizontal,
                !state.symmetry.vertical,
                state.symmetry.diagonal,
                state.symmetry.xAxis,
                state.symmetry.yAxis
              )
            }
            className={`px-1.5 py-0.5 rounded flex items-center gap-1 ${
              state.symmetry.vertical
                ? 'bg-cyan-500/25 text-cyan-200'
                : 'text-zinc-400 hover:text-zinc-200'
            }`}
          >
            <FlipVertical2 className="w-3 h-3" /> V
          </button>
          <button
            type="button"
            title="Diagonal Symmetry"
            onClick={() =>
              onSetSymmetry(
                state.symmetry.horizontal,
                state.symmetry.vertical,
                !state.symmetry.diagonal,
                state.symmetry.xAxis,
                state.symmetry.yAxis
              )
            }
            className={`px-1.5 py-0.5 rounded ${
              state.symmetry.diagonal
                ? 'bg-cyan-500/25 text-cyan-200'
                : 'text-zinc-400 hover:text-zinc-200'
            }`}
          >
            Diag
          </button>
        </div>

        <select
          aria-label="Tiled Mode"
          data-testid="tiled-mode-select"
          value={state.tiledMode}
          onChange={(e) =>
            onSetTiledMode((e.currentTarget as HTMLSelectElement).value as TiledModeId)
          }
          className="bg-zinc-950 border border-zinc-800 rounded px-1.5 py-0.5 text-zinc-300"
        >
          <option value="none">Tiled: Off</option>
          <option value="both">Tiled: 3×3 Both</option>
          <option value="x">Tiled: X Wrap</option>
          <option value="y">Tiled: Y Wrap</option>
        </select>

        <div className="flex items-center gap-0.5 bg-zinc-950 border border-zinc-800 rounded p-0.5">
          <button
            type="button"
            title="Pixel Grid (visible at ≥8x zoom)"
            onClick={() =>
              onSetGrid({ ...state.grid, pixelGridVisible: !state.grid.pixelGridVisible })
            }
            className={`px-1.5 py-0.5 rounded ${
              state.grid.pixelGridVisible
                ? 'bg-zinc-800 text-zinc-100'
                : 'text-zinc-500 hover:text-zinc-300'
            }`}
          >
            PxGrid
          </button>
          <button
            type="button"
            title="Tile Grid"
            onClick={() =>
              onSetGrid({ ...state.grid, tileGridVisible: !state.grid.tileGridVisible })
            }
            className={`px-1.5 py-0.5 rounded flex items-center gap-0.5 ${
              state.grid.tileGridVisible
                ? 'bg-indigo-500/25 text-indigo-200'
                : 'text-zinc-500 hover:text-zinc-300'
            }`}
          >
            <Grid className="w-3 h-3" /> {state.grid.gridWidth}×{state.grid.gridHeight}
          </button>
          <button
            type="button"
            title="Snap to Tile Grid"
            onClick={() => onSetGrid({ ...state.grid, snapToGrid: !state.grid.snapToGrid })}
            className={`px-1 py-0.5 rounded ${
              state.grid.snapToGrid
                ? 'bg-indigo-500/25 text-indigo-200'
                : 'text-zinc-500 hover:text-zinc-300'
            }`}
          >
            <Magnet className="w-3 h-3" />
          </button>
        </div>
      </div>
    </div>
  );
};
