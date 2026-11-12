import { type FC, useState } from 'hono/jsx/dom';
import { X } from '../icons';
import type { ColorModeId } from '../../wasm/engineClient';

interface NewSpriteModalProps {
  onClose: () => void;
  onCreate: (
    name: string,
    width: number,
    height: number,
    colorMode: ColorModeId,
    presetPalette: string
  ) => void;
}

const SIZE_PRESETS: Array<[string, number, number]> = [
  ['16×16 Icon', 16, 16],
  ['32×32 Character', 32, 32],
  ['48×48 Portrait', 48, 48],
  ['64×64 Boss', 64, 64],
  ['128×128 Scene', 128, 128],
];

export const NewSpriteModal: FC<NewSpriteModalProps> = ({ onClose, onCreate }) => {
  const [name, setName] = useState('Untitled Sprite');
  const [width, setWidth] = useState(32);
  const [height, setHeight] = useState(32);
  const [colorMode, setColorMode] = useState<ColorModeId>('rgba');
  const [palettePreset, setPalettePreset] = useState('endesga-32');

  const handleSubmit = () => {
    const w = Math.max(1, Math.min(2048, Math.round(width)));
    const h = Math.max(1, Math.min(2048, Math.round(height)));
    onCreate(name.trim() || 'Untitled Sprite', w, h, colorMode, palettePreset);
  };

  return (
    <div className="fixed inset-0 bg-black/70 backdrop-blur-xs flex items-center justify-center z-50 p-4">
      <div
        role="dialog"
        aria-modal="true"
        data-testid="new-sprite-modal"
        onKeyDown={(e: KeyboardEvent) => {
          if (e.key === 'Escape') {
            onClose();
          } else if (e.key === 'Enter') {
            e.preventDefault();
            handleSubmit();
          }
        }}
        className="w-full max-w-md rounded-xl bg-zinc-900 border border-zinc-700/90 shadow-2xl overflow-hidden"
      >
        <div className="px-4 py-3 border-b border-zinc-800 flex items-center justify-between">
          <h2 className="text-sm font-semibold text-zinc-100">Create New Sprite</h2>
          <button
            type="button"
            onClick={onClose}
            className="p-1 rounded hover:bg-zinc-800 text-zinc-400"
          >
            <X className="w-4 h-4" />
          </button>
        </div>

        <div className="p-4 flex flex-col gap-3.5 text-xs">
          <label className="flex flex-col gap-1 text-zinc-300">
            Sprite Name
            <input
              type="text"
              data-testid="new-sprite-name"
              value={name}
              onChange={(e: Event) => setName((e.currentTarget as HTMLInputElement).value)}
              className="bg-zinc-950 border border-zinc-700 rounded-md px-2.5 py-1.5 text-zinc-100"
            />
          </label>

          <div className="flex flex-wrap gap-1.5">
            {SIZE_PRESETS.map(([label, pw, ph]) => (
              <button
                key={label}
                type="button"
                onClick={() => {
                  setWidth(pw);
                  setHeight(ph);
                }}
                className={`px-2 py-1 rounded border text-[11px] ${
                  width === pw && height === ph
                    ? 'bg-indigo-600/25 border-indigo-500 text-indigo-200'
                    : 'bg-zinc-950 border-zinc-800 text-zinc-400 hover:text-zinc-200'
                }`}
              >
                {label}
              </button>
            ))}
          </div>

          <div className="grid grid-cols-2 gap-3">
            <label className="flex flex-col gap-1 text-zinc-300">
              Width (px)
              <input
                type="number"
                min={1}
                max={2048}
                data-testid="new-sprite-width"
                value={width}
                onChange={(e: Event) =>
                  setWidth(Number((e.currentTarget as HTMLInputElement).value) || 1)
                }
                className="bg-zinc-950 border border-zinc-700 rounded-md px-2.5 py-1.5 font-mono text-zinc-100"
              />
            </label>
            <label className="flex flex-col gap-1 text-zinc-300">
              Height (px)
              <input
                type="number"
                min={1}
                max={2048}
                data-testid="new-sprite-height"
                value={height}
                onChange={(e: Event) =>
                  setHeight(Number((e.currentTarget as HTMLInputElement).value) || 1)
                }
                className="bg-zinc-950 border border-zinc-700 rounded-md px-2.5 py-1.5 font-mono text-zinc-100"
              />
            </label>
          </div>

          <div className="grid grid-cols-2 gap-3">
            <label className="flex flex-col gap-1 text-zinc-300">
              Color Mode
              <select
                value={colorMode}
                onChange={(e: Event) =>
                  setColorMode((e.currentTarget as HTMLSelectElement).value as ColorModeId)
                }
                className="bg-zinc-950 border border-zinc-700 rounded-md px-2 py-1.5 text-zinc-100"
              >
                <option value="rgba">RGBA (32-bit)</option>
                <option value="indexed">Indexed (Palette)</option>
                <option value="grayscale">Grayscale</option>
              </select>
            </label>
            <label className="flex flex-col gap-1 text-zinc-300">
              Starting Palette
              <select
                value={palettePreset}
                onChange={(e: Event) =>
                  setPalettePreset((e.currentTarget as HTMLSelectElement).value)
                }
                className="bg-zinc-950 border border-zinc-700 rounded-md px-2 py-1.5 text-zinc-100"
              >
                <option value="endesga-32">ENDESGA 32</option>
                <option value="pico-8">PICO-8 (16)</option>
                <option value="sweetie-16">Sweetie 16</option>
                <option value="db16">DawnBringer 16</option>
                <option value="db32">DawnBringer 32</option>
                <option value="gameboy">Game Boy (4)</option>
                <option value="grayscale-16">Grayscale 16</option>
              </select>
            </label>
          </div>
        </div>

        <div className="px-4 py-3 border-t border-zinc-800 flex justify-end gap-2 bg-zinc-950/50">
          <button
            type="button"
            onClick={onClose}
            className="px-3 py-1.5 rounded-md bg-zinc-800 hover:bg-zinc-700 text-zinc-200 text-xs"
          >
            Cancel
          </button>
          <button
            type="button"
            data-testid="confirm-new-sprite"
            onClick={handleSubmit}
            className="px-3.5 py-1.5 rounded-md bg-indigo-600 hover:bg-indigo-500 text-white text-xs font-medium"
          >
            Create Sprite
          </button>
        </div>
      </div>
    </div>
  );
};
