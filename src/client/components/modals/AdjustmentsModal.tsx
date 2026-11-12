import { type FC, useEffect, useMemo, useState } from 'hono/jsx/dom';
import { X } from '../icons';
import type { FxRequest, SpriteTabSession } from '../../wasm/engineClient';
import { hexToRgbHex6, normalizeHex8 } from '../../utils/colorUtils';

export type FxTabKind =
  | 'outline'
  | 'brightness_contrast'
  | 'hsv'
  | 'color_curve'
  | 'replace_color'
  | 'invert'
  | 'convolution'
  | 'despeckle';

interface AdjustmentsModalProps {
  session: SpriteTabSession;
  initialTab: FxTabKind;
  primaryColor: string;
  secondaryColor: string;
  onPreviewRgba: (rgba: Uint8Array | null) => void;
  onClose: () => void;
}

export const AdjustmentsModal: FC<AdjustmentsModalProps> = ({
  session,
  initialTab,
  primaryColor,
  secondaryColor,
  onPreviewRgba,
  onClose,
}) => {
  const [tab, setTab] = useState<FxTabKind>(initialTab);
  const [scope, setScope] = useState<'cel' | 'frame' | 'all_frames' | 'sprite'>('cel');
  const [applyError, setApplyError] = useState<string | null>(null);

  // Outline state
  const [outlineColor, setOutlineColor] = useState(primaryColor);
  const [outlineMatrix, setOutlineMatrix] = useState<
    'Cross4' | 'Square8' | 'Horizontal' | 'Vertical' | 'DropShadowBottomRight'
  >('Cross4');

  // Brightness / Contrast
  const [brightness, setBrightness] = useState(0);
  const [contrast, setContrast] = useState(0);

  // HSV
  const [hueDelta, setHueDelta] = useState(0);
  const [satDelta, setSatDelta] = useState(0);
  const [valDelta, setValDelta] = useState(0);

  // Curve
  const [gamma, setGamma] = useState(1.0);

  // Replace Color
  const [replaceFrom, setReplaceFrom] = useState(secondaryColor);
  const [replaceTo, setReplaceTo] = useState(primaryColor);
  const [replaceTol, setReplaceTol] = useState(16);

  // Convolution
  const [convPreset, setConvPreset] = useState<'Blur' | 'Sharpen' | 'Emboss' | 'EdgeDetect'>(
    'Sharpen'
  );

  const fxRequest: FxRequest = useMemo(() => {
    switch (tab) {
      case 'outline':
        return {
          type: 'outline',
          color: normalizeHex8(outlineColor),
          matrix: outlineMatrix,
        };
      case 'brightness_contrast':
        return { type: 'brightness_contrast', brightness, contrast };
      case 'hsv':
        return {
          type: 'hsv',
          hue_delta: hueDelta,
          sat_delta: satDelta / 100,
          val_delta: valDelta / 100,
        };
      case 'color_curve':
        return { type: 'color_curve', gamma };
      case 'replace_color':
        return {
          type: 'replace_color',
          from: normalizeHex8(replaceFrom),
          to: normalizeHex8(replaceTo),
          tolerance: replaceTol,
        };
      case 'invert':
        return { type: 'invert' };
      case 'convolution':
        return { type: 'convolution', preset: convPreset };
      case 'despeckle':
        return { type: 'despeckle' };
    }
  }, [
    brightness,
    contrast,
    convPreset,
    gamma,
    hueDelta,
    outlineColor,
    outlineMatrix,
    replaceFrom,
    replaceTo,
    replaceTol,
    satDelta,
    tab,
    valDelta,
  ]);

  useEffect(() => {
    setApplyError(null);
    try {
      const preview = session.previewFxRgba(fxRequest, scope);
      onPreviewRgba(preview);
    } catch {
      onPreviewRgba(null);
    }
    return () => {
      onPreviewRgba(null);
    };
  }, [fxRequest, onPreviewRgba, scope, session]);

  const handleApply = () => {
    try {
      session.applyFx(fxRequest, scope);
      onPreviewRgba(null);
      onClose();
    } catch (err) {
      setApplyError(err instanceof Error ? err.message : String(err));
    }
  };

  return (
    <div className="fixed right-6 top-20 w-96 rounded-xl bg-zinc-900/95 backdrop-blur-md border border-zinc-700 shadow-2xl z-50 text-xs overflow-hidden">
      <div className="px-4 py-2.5 border-b border-zinc-800 flex items-center justify-between">
        <span className="font-semibold text-zinc-100">PixelFX & Color Adjustments (Live)</span>
        <button
          type="button"
          onClick={() => {
            onPreviewRgba(null);
            onClose();
          }}
          className="p-1 rounded hover:bg-zinc-800 text-zinc-400"
        >
          <X className="w-4 h-4" />
        </button>
      </div>

      {/* FX Selector Pills */}
      <div className="p-2.5 border-b border-zinc-800 flex flex-wrap gap-1 bg-zinc-950/60">
        {(
          [
            ['outline', 'Outline (Shift+O)'],
            ['brightness_contrast', 'Bri/Con'],
            ['hsv', 'HSV'],
            ['color_curve', 'Gamma Curve'],
            ['replace_color', 'Replace Color'],
            ['invert', 'Invert'],
            ['convolution', '3×3 Matrix'],
            ['despeckle', 'Despeckle'],
          ] as Array<[FxTabKind, string]>
        ).map(([id, label]) => (
          <button
            key={id}
            type="button"
            onClick={() => setTab(id)}
            className={`px-2 py-1 rounded text-[11px] ${
              tab === id
                ? 'bg-indigo-600 text-white font-medium'
                : 'bg-zinc-900 text-zinc-400 hover:text-zinc-200'
            }`}
          >
            {label}
          </button>
        ))}
      </div>

      {/* Dynamic FX Controls */}
      <div className="p-4 flex flex-col gap-3">
        {tab === 'outline' && (
          <>
            <div className="flex items-center justify-between">
              <span className="text-zinc-300">Outline Color</span>
              <div className="flex items-center gap-2">
                <input
                  type="color"
                  value={hexToRgbHex6(outlineColor)}
                  onChange={(e: Event) =>
                    setOutlineColor(
                      `${(e.currentTarget as HTMLInputElement).value.toUpperCase()}FF`
                    )
                  }
                  className="w-8 h-7 rounded bg-zinc-950 border border-zinc-700 cursor-pointer"
                />
                <span className="font-mono text-zinc-300">{normalizeHex8(outlineColor)}</span>
              </div>
            </div>
            <label className="flex flex-col gap-1 text-zinc-300">
              Neighborhood Matrix
              <select
                value={outlineMatrix}
                onChange={(e: Event) =>
                  setOutlineMatrix(
                    (e.currentTarget as HTMLSelectElement).value as
                      | 'Cross4'
                      | 'Square8'
                      | 'Horizontal'
                      | 'Vertical'
                      | 'DropShadowBottomRight'
                  )
                }
                className="bg-zinc-950 border border-zinc-700 rounded px-2 py-1.5 text-zinc-100"
              >
                <option value="Cross4">4-Neighbor Crisp Cross (Default)</option>
                <option value="Square8">8-Neighbor Full Square</option>
                <option value="Horizontal">Horizontal Left/Right</option>
                <option value="Vertical">Vertical Top/Bottom</option>
                <option value="DropShadowBottomRight">1px Drop Shadow (Bottom-Right)</option>
              </select>
            </label>
          </>
        )}

        {tab === 'brightness_contrast' && (
          <>
            <label className="flex flex-col gap-1 text-zinc-300">
              <div className="flex justify-between">
                <span>Brightness</span>
                <span className="font-mono">{brightness}</span>
              </div>
              <input
                type="range"
                min={-100}
                max={100}
                value={brightness}
                onChange={(e: Event) =>
                  setBrightness(Number((e.currentTarget as HTMLInputElement).value))
                }
                className="accent-indigo-500"
              />
            </label>
            <label className="flex flex-col gap-1 text-zinc-300">
              <div className="flex justify-between">
                <span>Contrast</span>
                <span className="font-mono">{contrast}</span>
              </div>
              <input
                type="range"
                min={-100}
                max={100}
                value={contrast}
                onChange={(e: Event) =>
                  setContrast(Number((e.currentTarget as HTMLInputElement).value))
                }
                className="accent-indigo-500"
              />
            </label>
          </>
        )}

        {tab === 'hsv' && (
          <>
            <label className="flex flex-col gap-1 text-zinc-300">
              <div className="flex justify-between">
                <span>Hue Shift</span>
                <span className="font-mono">{hueDelta}°</span>
              </div>
              <input
                type="range"
                min={-180}
                max={180}
                value={hueDelta}
                onChange={(e: Event) =>
                  setHueDelta(Number((e.currentTarget as HTMLInputElement).value))
                }
                className="accent-indigo-500"
              />
            </label>
            <label className="flex flex-col gap-1 text-zinc-300">
              <div className="flex justify-between">
                <span>Saturation</span>
                <span className="font-mono">{satDelta}%</span>
              </div>
              <input
                type="range"
                min={-100}
                max={100}
                value={satDelta}
                onChange={(e: Event) =>
                  setSatDelta(Number((e.currentTarget as HTMLInputElement).value))
                }
                className="accent-indigo-500"
              />
            </label>
            <label className="flex flex-col gap-1 text-zinc-300">
              <div className="flex justify-between">
                <span>Value / Lightness</span>
                <span className="font-mono">{valDelta}%</span>
              </div>
              <input
                type="range"
                min={-100}
                max={100}
                value={valDelta}
                onChange={(e: Event) =>
                  setValDelta(Number((e.currentTarget as HTMLInputElement).value))
                }
                className="accent-indigo-500"
              />
            </label>
          </>
        )}

        {tab === 'color_curve' && (
          <label className="flex flex-col gap-1 text-zinc-300">
            <div className="flex justify-between">
              <span>Gamma Exponent</span>
              <span className="font-mono">{gamma.toFixed(2)}</span>
            </div>
            <input
              type="range"
              min={0.2}
              max={3.5}
              step={0.05}
              value={gamma}
              onChange={(e: Event) =>
                setGamma(Number((e.currentTarget as HTMLInputElement).value))
              }
              className="accent-indigo-500"
            />
          </label>
        )}

        {tab === 'replace_color' && (
          <>
            <div className="grid grid-cols-2 gap-3">
              <label className="flex flex-col gap-1 text-zinc-300">
                Source Color
                <input
                  type="color"
                  value={hexToRgbHex6(replaceFrom)}
                  onChange={(e: Event) =>
                    setReplaceFrom(
                      `${(e.currentTarget as HTMLInputElement).value.toUpperCase()}FF`
                    )
                  }
                  className="w-full h-8 rounded bg-zinc-950 border border-zinc-700"
                />
              </label>
              <label className="flex flex-col gap-1 text-zinc-300">
                Target Color
                <input
                  type="color"
                  value={hexToRgbHex6(replaceTo)}
                  onChange={(e: Event) =>
                    setReplaceTo(
                      `${(e.currentTarget as HTMLInputElement).value.toUpperCase()}FF`
                    )
                  }
                  className="w-full h-8 rounded bg-zinc-950 border border-zinc-700"
                />
              </label>
            </div>
            <label className="flex flex-col gap-1 text-zinc-300">
              <div className="flex justify-between">
                <span>Tolerance</span>
                <span className="font-mono">{replaceTol}</span>
              </div>
              <input
                type="range"
                min={0}
                max={255}
                value={replaceTol}
                onChange={(e: Event) =>
                  setReplaceTol(Number((e.currentTarget as HTMLInputElement).value))
                }
                className="accent-indigo-500"
              />
            </label>
          </>
        )}

        {tab === 'convolution' && (
          <label className="flex flex-col gap-1 text-zinc-300">
            3×3 Convolution Kernel
            <select
              value={convPreset}
              onChange={(e: Event) =>
                setConvPreset(
                  (e.currentTarget as HTMLSelectElement).value as
                    | 'Blur'
                    | 'Sharpen'
                    | 'Emboss'
                    | 'EdgeDetect'
                )
              }
              className="bg-zinc-950 border border-zinc-700 rounded px-2 py-1.5 text-zinc-100"
            >
              <option value="Sharpen">Crisp Sharpen</option>
              <option value="Blur">Gaussian 3×3 Soften</option>
              <option value="Emboss">Directional Emboss</option>
              <option value="EdgeDetect">Laplacian Edge Detect</option>
            </select>
          </label>
        )}

        {(tab === 'invert' || tab === 'despeckle') && (
          <p className="text-zinc-400">
            Live preview active on canvas. Choose target scope below and click Apply FX.
          </p>
        )}

        <label className="flex items-center justify-between pt-2 border-t border-zinc-800 text-zinc-300">
          <span>Apply Scope</span>
          <select
            value={scope}
            onChange={(e: Event) =>
              setScope(
                (e.currentTarget as HTMLSelectElement).value as
                  | 'cel'
                  | 'frame'
                  | 'all_frames'
                  | 'sprite'
              )
            }
            className="bg-zinc-950 border border-zinc-700 rounded px-2 py-1 text-zinc-100"
          >
            <option value="cel">Active Cel Only</option>
            <option value="frame">Current Frame (All Layers)</option>
            <option value="all_frames">Active Layer (All Frames)</option>
            <option value="sprite">Entire Sprite (All Layers &amp; Frames)</option>
          </select>
        </label>

        {applyError && (
          <div className="p-2 rounded bg-red-950/60 border border-red-500/40 text-red-200 text-[11px]">
            {applyError}
          </div>
        )}
      </div>

      <div className="px-4 py-2.5 border-t border-zinc-800 flex justify-end gap-2 bg-zinc-950/60">
        <button
          type="button"
          onClick={() => {
            onPreviewRgba(null);
            onClose();
          }}
          className="px-3 py-1.5 rounded bg-zinc-800 hover:bg-zinc-700 text-zinc-300"
        >
          Cancel
        </button>
        <button
          type="button"
          data-testid="apply-fx-btn"
          onClick={handleApply}
          className="px-3.5 py-1.5 rounded bg-indigo-600 hover:bg-indigo-500 text-white font-medium"
        >
          Apply FX
        </button>
      </div>
    </div>
  );
};
