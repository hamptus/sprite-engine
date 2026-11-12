import { type FC, useEffect, useMemo, useRef, useState } from 'hono/jsx/dom';
import {
  ArrowLeftRight,
  Download,
  Plus,
  Sparkles,
  Trash2,
  Upload,
} from './icons';
import {
  getColorHarmonies,
  getShadingRamp,
  type SpriteTabSession,
  type ToolSettings,
} from '../wasm/engineClient';
import {
  hexToCssRgba,
  hexToHsva,
  hsvaToHex,
  normalizeHex8,
} from '../utils/colorUtils';
import { downloadTextFile, sanitizeFilename } from '../utils/fileDownload';

interface ColorPalettePanelProps {
  session: SpriteTabSession;
  revision: number;
  settings: ToolSettings;
  onUpdateSettings: (patch: Partial<ToolSettings>) => void;
  onSwapColors: () => void;
  onNotify?: (msg: string) => void;
}

export const ColorPalettePanel: FC<ColorPalettePanelProps> = ({
  session,
  revision,
  settings,
  onUpdateSettings,
  onSwapColors,
  onNotify,
}) => {
  const svCanvasRef = useRef<HTMLCanvasElement | null>(null);
  const fileInputRef = useRef<HTMLInputElement | null>(null);

  const hsva = useMemo(() => hexToHsva(settings.primary), [settings.primary]);
  const [hueDraft, setHueDraft] = useState(hsva.h);
  const [hexInput, setHexInput] = useState(settings.primary);
  const [selectedPaletteIdx, setSelectedPaletteIdx] = useState<number | null>(null);

  useEffect(() => {
    setHexInput(settings.primary);
    if (hsva.s > 0.01) {
      setHueDraft(hsva.h);
    }
  }, [settings.primary, hsva.h, hsva.s]);

  useEffect(() => {
    const canvas = svCanvasRef.current;
    if (!canvas) return;
    const ctx = canvas.getContext('2d');
    if (!ctx) return;

    const w = canvas.width;
    const h = canvas.height;

    ctx.fillStyle = `hsl(${hueDraft}, 100%, 50%)`;
    ctx.fillRect(0, 0, w, h);

    const whiteGrad = ctx.createLinearGradient(0, 0, w, 0);
    whiteGrad.addColorStop(0, 'rgba(255,255,255,1)');
    whiteGrad.addColorStop(1, 'rgba(255,255,255,0)');
    ctx.fillStyle = whiteGrad;
    ctx.fillRect(0, 0, w, h);

    const blackGrad = ctx.createLinearGradient(0, 0, 0, h);
    blackGrad.addColorStop(0, 'rgba(0,0,0,0)');
    blackGrad.addColorStop(1, 'rgba(0,0,0,1)');
    ctx.fillStyle = blackGrad;
    ctx.fillRect(0, 0, w, h);

    const cx = hsva.s * w;
    const cy = (1 - hsva.v) * h;
    ctx.strokeStyle = hsva.v > 0.55 ? '#09090b' : '#ffffff';
    ctx.lineWidth = 2;
    ctx.beginPath();
    ctx.arc(cx, cy, 5, 0, Math.PI * 2);
    ctx.stroke();
  }, [hueDraft, hsva.s, hsva.v]);

  useEffect(() => {
    const el = fileInputRef.current;
    if (!el) return;
    const onFileChange = async () => {
      const file = el.files?.[0];
      if (!file) return;
      try {
        const text = await file.text();
        const lower = file.name.toLowerCase();
        const fmt = lower.endsWith('.pal') ? 'pal' : lower.endsWith('.hex') ? 'hex' : 'gpl';
        session.importPaletteText(text, fmt);
        onNotify?.(`Imported palette ${file.name}`);
      } catch (err) {
        onNotify?.(`Palette import failed: ${err instanceof Error ? err.message : String(err)}`);
      } finally {
        el.value = '';
      }
    };
    el.addEventListener('change', onFileChange);
    return () => el.removeEventListener('change', onFileChange);
  }, [session]);

  const pickSvFromEvent = (e: PointerEvent) => {
    const target = e.currentTarget as HTMLCanvasElement;
    const rect = target.getBoundingClientRect();
    const s = Math.max(0, Math.min(1, (e.clientX - rect.left) / rect.width));
    const v = Math.max(0, Math.min(1, 1 - (e.clientY - rect.top) / rect.height));
    const nextHex = hsvaToHex(hueDraft, s, v, hsva.a);
    onUpdateSettings({ primary: nextHex });
  };

  const shadingRamp = useMemo(() => {
    try {
      return getShadingRamp(settings.primary, 7);
    } catch {
      return [];
    }
  }, [settings.primary]);

  const harmonies = useMemo(() => {
    try {
      return getColorHarmonies(settings.primary);
    } catch {
      return { complementary: [], triadic: [], analogous: [], splitComplementary: [] };
    }
  }, [settings.primary]);

  const paletteColors = session.state.palette.colors;
  void revision;

  return (
    <section className="flex flex-col border-b border-zinc-800 p-2.5 gap-2.5 shrink-0">
      <div className="flex items-center justify-between">
        <span className="text-[11px] font-semibold uppercase tracking-wider text-zinc-400">
          Color Studio
        </span>
        <span className="text-[10px] font-mono text-zinc-500">
          {session.state.colorMode.toUpperCase()}
        </span>
      </div>

      <canvas
        ref={svCanvasRef}
        width={232}
        height={112}
        data-testid="sv-color-picker"
        onPointerDown={(e) => {
          (e.currentTarget as HTMLCanvasElement).setPointerCapture(e.pointerId);
          pickSvFromEvent(e);
        }}
        onPointerMove={(e) => {
          if (e.buttons === 1) pickSvFromEvent(e);
        }}
        className="w-full h-28 rounded-md border border-zinc-700/80 cursor-crosshair block"
      />

      <div className="flex flex-col gap-1.5">
        <input
          type="range"
          aria-label="Hue"
          min={0}
          max={360}
          value={Math.round(hueDraft)}
          onChange={(e) => {
            const h = Number((e.currentTarget as HTMLInputElement).value);
            setHueDraft(h);
            onUpdateSettings({
              primary: hsvaToHex(h, Math.max(0.05, hsva.s), Math.max(0.05, hsva.v), hsva.a),
            });
          }}
          className="w-full h-2.5 rounded-lg appearance-none cursor-pointer"
          style="background: linear-gradient(to right, #ff0000 0%, #ffff00 17%, #00ff00 33%, #00ffff 50%, #0000ff 67%, #ff00ff 83%, #ff0000 100%)"
        />

        <div className="flex items-center gap-2">
          <span className="text-[10px] font-mono text-zinc-500 w-7">
            A:{Math.round(hsva.a * 255)}
          </span>
          <input
            type="range"
            aria-label="Alpha"
            min={0}
            max={255}
            value={Math.round(hsva.a * 255)}
            onChange={(e) => {
              const a = Number((e.currentTarget as HTMLInputElement).value) / 255;
              onUpdateSettings({ primary: hsvaToHex(hueDraft, hsva.s, hsva.v, a) });
            }}
            className="flex-1 h-2 accent-indigo-500 cursor-pointer"
          />
        </div>
      </div>

      <div className="flex items-center gap-1.5">
        <button
          type="button"
          onClick={onSwapColors}
          title="Primary / Secondary (Click to Swap — X)"
          className="flex items-center gap-1 p-1 rounded bg-zinc-900 border border-zinc-800 hover:border-zinc-700"
        >
          <span className="w-5 h-5 rounded-xs border border-white/80 checkerboard-dark overflow-hidden block">
            <span
              className="w-full h-full block"
              style={{ backgroundColor: hexToCssRgba(settings.primary) }}
            />
          </span>
          <ArrowLeftRight className="w-3 h-3 text-zinc-400" />
          <span className="w-4 h-4 rounded-xs border border-zinc-600 checkerboard-dark overflow-hidden block">
            <span
              className="w-full h-full block"
              style={{ backgroundColor: hexToCssRgba(settings.secondary) }}
            />
          </span>
        </button>

        <input
          type="text"
          data-testid="primary-hex-input"
          value={hexInput}
          onChange={(e) => setHexInput((e.currentTarget as HTMLInputElement).value)}
          onBlur={() => {
            const norm = normalizeHex8(hexInput, settings.primary);
            setHexInput(norm);
            onUpdateSettings({ primary: norm });
          }}
          onKeyDown={(e) => {
            if (e.key === 'Enter') {
              const currentVal = (e.currentTarget as HTMLInputElement).value;
              const norm = normalizeHex8(currentVal, settings.primary);
              setHexInput(norm);
              onUpdateSettings({ primary: norm });
            }
          }}
          className="flex-1 min-w-0 bg-zinc-950 border border-zinc-800 rounded px-2 py-1 text-xs font-mono text-zinc-100"
        />

        <button
          type="button"
          title="Add Primary Color to Palette"
          onClick={() => session.addPaletteColor(settings.primary)}
          className="h-7 w-7 rounded bg-zinc-900 hover:bg-zinc-800 border border-zinc-800 text-zinc-300 flex items-center justify-center"
        >
          <Plus className="w-3.5 h-3.5" />
        </button>
      </div>

      <div className="flex flex-col gap-1">
        <div className="flex items-center justify-between">
          <span className="text-[10px] text-zinc-400">Hue-Shifted Shading Ramp</span>
          <button
            type="button"
            onClick={() =>
              onUpdateSettings({
                tool: 'shading',
                ink: 'Shading',
                shadingRamp,
              })
            }
            className="text-[10px] text-indigo-400 hover:text-indigo-300 flex items-center gap-0.5"
          >
            <Sparkles className="w-2.5 h-2.5" /> Use Shading Ink
          </button>
        </div>
        <div className="grid grid-cols-7 gap-0.5 rounded overflow-hidden border border-zinc-800">
          {shadingRamp.map((hex, i) => (
            <button
              key={`${hex}-${i}`}
              type="button"
              title={`Shading Step ${i + 1}: ${hex}`}
              onClick={() => onUpdateSettings({ primary: hex })}
              onContextMenu={(e) => {
                e.preventDefault();
                onUpdateSettings({ secondary: hex });
              }}
              className="h-4 w-full"
              style={{ backgroundColor: hexToCssRgba(hex) }}
            />
          ))}
        </div>

        <div className="flex items-center justify-between pt-0.5">
          <span className="text-[10px] text-zinc-500">Harmonies</span>
          <div className="flex items-center gap-1">
            {[
              ...harmonies.complementary,
              ...harmonies.analogous,
              ...harmonies.triadic,
            ].map((hex, idx) => (
              <button
                key={`${hex}-${idx}`}
                type="button"
                title={hex}
                onClick={() => onUpdateSettings({ primary: hex })}
                className="w-3.5 h-3.5 rounded-xs border border-zinc-700"
                style={{ backgroundColor: hexToCssRgba(hex) }}
              />
            ))}
          </div>
        </div>
      </div>

      <div className="flex flex-col gap-1.5 pt-1 border-t border-zinc-800/80">
        <div className="flex items-center justify-between gap-1">
          <select
            aria-label="Palette Preset"
            data-testid="palette-preset-select"
            value=""
            onChange={(e) => {
              const sel = e.currentTarget as HTMLSelectElement;
              if (sel.value) {
                session.loadPalettePreset(sel.value);
                sel.value = '';
              }
            }}
            className="flex-1 min-w-0 bg-zinc-950 border border-zinc-800 rounded px-1.5 py-1 text-[11px] text-zinc-200"
          >
            <option value="" disabled>
              {session.state.palette.name} ({paletteColors.length})
            </option>
            <option value="endesga-32">Preset: ENDESGA 32</option>
            <option value="pico-8">Preset: PICO-8 (16)</option>
            <option value="sweetie-16">Preset: Sweetie 16</option>
            <option value="db16">Preset: DawnBringer 16</option>
            <option value="db32">Preset: DawnBringer 32</option>
            <option value="gameboy">Preset: Game Boy (4)</option>
            <option value="grayscale-16">Preset: Grayscale 16</option>
          </select>

          <button
            type="button"
            title="Sort Palette by Luminance"
            onClick={() => session.sortPalette('luminance')}
            className="px-1.5 py-1 rounded bg-zinc-900 hover:bg-zinc-800 border border-zinc-800 text-[10px] text-zinc-300"
          >
            Sort
          </button>
          <button
            type="button"
            title="Extract 16-Color Palette from Active Sprite (Median Cut)"
            onClick={() => session.quantizePaletteFromSprite(16)}
            className="px-1.5 py-1 rounded bg-zinc-900 hover:bg-zinc-800 border border-zinc-800 text-[10px] text-zinc-300"
          >
            Auto
          </button>
          <button
            type="button"
            title="Import .gpl / .pal / .hex Palette"
            onClick={() => fileInputRef.current?.click()}
            className="p-1 rounded bg-zinc-900 hover:bg-zinc-800 border border-zinc-800 text-zinc-300"
          >
            <Upload className="w-3 h-3" />
          </button>
          <button
            type="button"
            title="Export GIMP .gpl Palette"
            onClick={() =>
              downloadTextFile(
                `${sanitizeFilename(session.state.palette.name)}.gpl`,
                session.exportPaletteText('gpl')
              )
            }
            className="p-1 rounded bg-zinc-900 hover:bg-zinc-800 border border-zinc-800 text-zinc-300"
          >
            <Download className="w-3 h-3" />
          </button>
          {selectedPaletteIdx !== null && paletteColors.length > 1 && (
            <button
              type="button"
              title="Remove Selected Swatch"
              onClick={() => {
                try {
                  session.removePaletteColor(selectedPaletteIdx);
                  setSelectedPaletteIdx(null);
                } catch (err) {
                  onNotify?.(err instanceof Error ? err.message : String(err));
                }
              }}
              className="p-1 rounded bg-zinc-900 hover:bg-red-950 border border-zinc-800 text-zinc-400 hover:text-red-300"
            >
              <Trash2 className="w-3 h-3" />
            </button>
          )}
          <input
            ref={fileInputRef}
            type="file"
            accept=".gpl,.pal,.hex,.txt"
            className="hidden"
          />
        </div>

        <div className="grid grid-cols-8 gap-1 max-h-32 overflow-y-auto pr-0.5">
          {paletteColors.map((hex, idx) => {
            const isPrimary = hex.toUpperCase() === settings.primary.toUpperCase();
            return (
              <button
                key={`${idx}-${hex}`}
                type="button"
                title={`#${idx} ${hex} (Right-click: Secondary, Shift-click: Ramp)`}
                onClick={(e) => {
                  if (e.shiftKey && selectedPaletteIdx !== null && selectedPaletteIdx !== idx) {
                    session.paletteRamp(selectedPaletteIdx, idx);
                  } else {
                    onUpdateSettings({ primary: hex });
                  }
                  setSelectedPaletteIdx(idx);
                }}
                onContextMenu={(e) => {
                  e.preventDefault();
                  onUpdateSettings({ secondary: hex });
                }}
                className={`h-5 rounded-xs checkerboard-dark overflow-hidden border transition-transform ${
                  isPrimary
                    ? 'border-white ring-1 ring-indigo-400 scale-105 z-10'
                    : selectedPaletteIdx === idx
                      ? 'border-indigo-400'
                      : 'border-zinc-800 hover:border-zinc-500'
                }`}
              >
                <span
                  className="w-full h-full block"
                  style={{ backgroundColor: hexToCssRgba(hex) }}
                />
              </button>
            );
          })}
        </div>
      </div>
    </section>
  );
};
