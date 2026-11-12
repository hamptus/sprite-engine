import { type FC, useState } from 'hono/jsx/dom';
import { X } from '../icons';
import type { SpriteTabSession } from '../../wasm/engineClient';

interface ResizeSpriteModalProps {
  session: SpriteTabSession;
  onClose: () => void;
}

export const ResizeSpriteModal: FC<ResizeSpriteModalProps> = ({ session, onClose }) => {
  const [mode, setMode] = useState<'sprite' | 'canvas'>('sprite');
  const [width, setWidth] = useState(session.state.width);
  const [height, setHeight] = useState(session.state.height);
  const [anchorX, setAnchorX] = useState<-1 | 0 | 1>(0);
  const [anchorY, setAnchorY] = useState<-1 | 0 | 1>(0);
  const [error, setError] = useState<string | null>(null);

  const handleApply = () => {
    const w = Math.max(1, Math.min(4096, Math.round(width)));
    const h = Math.max(1, Math.min(4096, Math.round(height)));

    try {
      setError(null);
      if (mode === 'sprite') {
        session.resizeSprite(w, h);
      } else {
        const diffX = w - session.state.width;
        const diffY = h - session.state.height;
        const offsetX = anchorX === -1 ? 0 : anchorX === 0 ? Math.floor(diffX / 2) : diffX;
        const offsetY = anchorY === -1 ? 0 : anchorY === 0 ? Math.floor(diffY / 2) : diffY;
        session.resizeCanvas(w, h, offsetX, offsetY);
      }
      onClose();
    } catch (err) {
      setError(err instanceof Error ? err.message : String(err));
    }
  };

  return (
    <div className="fixed inset-0 bg-black/70 backdrop-blur-xs flex items-center justify-center z-50 p-4">
      <div
        role="dialog"
        aria-modal="true"
        onKeyDown={(e: KeyboardEvent) => {
          if (e.key === 'Escape') {
            onClose();
          } else if (e.key === 'Enter') {
            e.preventDefault();
            handleApply();
          }
        }}
        className="w-full max-w-sm rounded-xl bg-zinc-900 border border-zinc-700 shadow-2xl overflow-hidden text-xs"
      >
        <div className="px-4 py-3 border-b border-zinc-800 flex items-center justify-between">
          <h2 className="text-sm font-semibold text-zinc-100">Sprite & Canvas Size</h2>
          <button
            type="button"
            onClick={onClose}
            className="p-1 rounded hover:bg-zinc-800 text-zinc-400"
          >
            <X className="w-4 h-4" />
          </button>
        </div>

        <div className="p-4 flex flex-col gap-3.5">
          <div className="grid grid-cols-2 rounded-md border border-zinc-800 overflow-hidden">
            <button
              type="button"
              onClick={() => setMode('sprite')}
              className={`py-1.5 font-medium ${
                mode === 'sprite'
                  ? 'bg-indigo-600 text-white'
                  : 'bg-zinc-950 text-zinc-400 hover:text-zinc-200'
              }`}
            >
              Scale Sprite
            </button>
            <button
              type="button"
              onClick={() => setMode('canvas')}
              className={`py-1.5 font-medium ${
                mode === 'canvas'
                  ? 'bg-indigo-600 text-white'
                  : 'bg-zinc-950 text-zinc-400 hover:text-zinc-200'
              }`}
            >
              Canvas Bounds
            </button>
          </div>

          <div className="flex gap-1.5">
            {[0.5, 2, 3, 4].map((mult) => (
              <button
                key={mult}
                type="button"
                onClick={() => {
                  setWidth(Math.max(1, Math.round(session.state.width * mult)));
                  setHeight(Math.max(1, Math.round(session.state.height * mult)));
                }}
                className="flex-1 py-1 rounded bg-zinc-950 border border-zinc-800 hover:border-zinc-600 text-zinc-300 font-mono"
              >
                {mult}×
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
                value={width}
                onChange={(e: Event) =>
                  setWidth(Number((e.currentTarget as HTMLInputElement).value) || 1)
                }
                className="bg-zinc-950 border border-zinc-700 rounded px-2 py-1.5 font-mono text-zinc-100"
              />
            </label>
            <label className="flex flex-col gap-1 text-zinc-300">
              Height (px)
              <input
                type="number"
                min={1}
                max={2048}
                value={height}
                onChange={(e: Event) =>
                  setHeight(Number((e.currentTarget as HTMLInputElement).value) || 1)
                }
                className="bg-zinc-950 border border-zinc-700 rounded px-2 py-1.5 font-mono text-zinc-100"
              />
            </label>
          </div>

          {mode === 'canvas' && (
            <div className="flex items-center justify-between">
              <span className="text-zinc-400">9-Way Anchor</span>
              <div className="grid grid-cols-3 gap-1">
                {([-1, 0, 1] as const).map((ay) =>
                  ([-1, 0, 1] as const).map((ax) => (
                    <button
                      key={`${ax}-${ay}`}
                      type="button"
                      onClick={() => {
                        setAnchorX(ax);
                        setAnchorY(ay);
                      }}
                      className={`w-6 h-6 rounded border ${
                        anchorX === ax && anchorY === ay
                          ? 'bg-indigo-600 border-indigo-400'
                          : 'bg-zinc-950 border-zinc-800 hover:border-zinc-600'
                      }`}
                    />
                  ))
                )}
              </div>
            </div>
          )}

          {error && (
            <div className="p-2 rounded bg-red-950/60 border border-red-500/40 text-red-200 text-[11px]">
              {error}
            </div>
          )}
        </div>

        <div className="px-4 py-3 border-t border-zinc-800 flex justify-end gap-2 bg-zinc-950/50">
          <button
            type="button"
            onClick={onClose}
            className="px-3 py-1.5 rounded bg-zinc-800 text-zinc-300"
          >
            Cancel
          </button>
          <button
            type="button"
            onClick={handleApply}
            className="px-3.5 py-1.5 rounded bg-indigo-600 hover:bg-indigo-500 text-white font-medium"
          >
            Apply Resize
          </button>
        </div>
      </div>
    </div>
  );
};
