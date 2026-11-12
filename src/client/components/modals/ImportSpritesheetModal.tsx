import React, { useState } from 'react';
import { Upload, X } from 'lucide-react';

interface ImportSpritesheetModalProps {
  onClose: () => void;
  onImport: (params: {
    name: string;
    pngBytes: Uint8Array;
    tileW: number;
    tileH: number;
    offsetX: number;
    offsetY: number;
    spacingX: number;
    spacingY: number;
    durationMs: number;
    skipEmpty: boolean;
  }) => void;
}

export const ImportSpritesheetModal: React.FC<ImportSpritesheetModalProps> = ({
  onClose,
  onImport,
}) => {
  const [name, setName] = useState('Imported Sheet');
  const [pngBytes, setPngBytes] = useState<Uint8Array | null>(null);
  const [tileW, setTileW] = useState(32);
  const [tileH, setTileH] = useState(32);
  const [offsetX, setOffsetX] = useState(0);
  const [offsetY, setOffsetY] = useState(0);
  const [spacingX, setSpacingX] = useState(0);
  const [spacingY, setSpacingY] = useState(0);
  const [durationMs, setDurationMs] = useState(100);
  const [skipEmpty, setSkipEmpty] = useState(true);
  const [errorMsg, setErrorMsg] = useState<string | null>(null);

  const handleFile = async (e: React.ChangeEvent<HTMLInputElement>) => {
    const f = e.target.files?.[0];
    if (!f) return;
    setName(f.name.replace(/\.[^.]+$/, '') || 'Imported Sheet');
    setPngBytes(new Uint8Array(await f.arrayBuffer()));
    setErrorMsg(null);
  };

  const handleSubmit = (e: React.FormEvent) => {
    e.preventDefault();
    if (!pngBytes) {
      setErrorMsg('Please choose a PNG sprite sheet file first.');
      return;
    }
    try {
      onImport({
        name,
        pngBytes,
        tileW: Math.max(1, tileW),
        tileH: Math.max(1, tileH),
        offsetX: Math.max(0, offsetX),
        offsetY: Math.max(0, offsetY),
        spacingX: Math.max(0, spacingX),
        spacingY: Math.max(0, spacingY),
        durationMs: Math.max(10, durationMs),
        skipEmpty,
      });
    } catch (err) {
      setErrorMsg(err instanceof Error ? err.message : String(err));
    }
  };

  return (
    <div className="fixed inset-0 bg-black/75 backdrop-blur-xs flex items-center justify-center z-50 p-4">
      <form
        onSubmit={handleSubmit}
        className="w-full max-w-md rounded-xl bg-zinc-900 border border-zinc-700 shadow-2xl overflow-hidden text-xs"
      >
        <div className="px-4 py-3 border-b border-zinc-800 flex items-center justify-between">
          <h2 className="text-sm font-semibold text-zinc-100">Import Sprite Sheet Grid</h2>
          <button
            type="button"
            onClick={onClose}
            className="p-1 rounded hover:bg-zinc-800 text-zinc-400"
          >
            <X className="w-4 h-4" />
          </button>
        </div>

        <div className="p-4 flex flex-col gap-3">
          <label className="flex items-center justify-center gap-2 px-3 py-3 rounded-lg border border-dashed border-zinc-700 hover:border-indigo-500 bg-zinc-950 cursor-pointer text-zinc-300">
            <Upload className="w-4 h-4 text-indigo-400" />
            <span>{pngBytes ? `${name}.png (${pngBytes.byteLength} bytes)` : 'Select PNG Sprite Sheet...'}</span>
            <input type="file" accept="image/png" onChange={handleFile} className="hidden" />
          </label>

          <div className="grid grid-cols-2 gap-2.5">
            <label className="flex flex-col gap-1 text-zinc-300">
              Cell Width (px)
              <input
                type="number"
                min={1}
                value={tileW}
                onChange={(e) => setTileW(Number(e.target.value) || 1)}
                className="bg-zinc-950 border border-zinc-700 rounded px-2 py-1 font-mono text-zinc-100"
              />
            </label>
            <label className="flex flex-col gap-1 text-zinc-300">
              Cell Height (px)
              <input
                type="number"
                min={1}
                value={tileH}
                onChange={(e) => setTileH(Number(e.target.value) || 1)}
                className="bg-zinc-950 border border-zinc-700 rounded px-2 py-1 font-mono text-zinc-100"
              />
            </label>
            <label className="flex flex-col gap-1 text-zinc-300">
              Offset X
              <input
                type="number"
                min={0}
                value={offsetX}
                onChange={(e) => setOffsetX(Number(e.target.value) || 0)}
                className="bg-zinc-950 border border-zinc-700 rounded px-2 py-1 font-mono text-zinc-100"
              />
            </label>
            <label className="flex flex-col gap-1 text-zinc-300">
              Offset Y
              <input
                type="number"
                min={0}
                value={offsetY}
                onChange={(e) => setOffsetY(Number(e.target.value) || 0)}
                className="bg-zinc-950 border border-zinc-700 rounded px-2 py-1 font-mono text-zinc-100"
              />
            </label>
            <label className="flex flex-col gap-1 text-zinc-300">
              Spacing X
              <input
                type="number"
                min={0}
                value={spacingX}
                onChange={(e) => setSpacingX(Number(e.target.value) || 0)}
                className="bg-zinc-950 border border-zinc-700 rounded px-2 py-1 font-mono text-zinc-100"
              />
            </label>
            <label className="flex flex-col gap-1 text-zinc-300">
              Spacing Y
              <input
                type="number"
                min={0}
                value={spacingY}
                onChange={(e) => setSpacingY(Number(e.target.value) || 0)}
                className="bg-zinc-950 border border-zinc-700 rounded px-2 py-1 font-mono text-zinc-100"
              />
            </label>
          </div>

          <div className="flex items-center justify-between pt-1">
            <label className="flex items-center gap-1.5 text-zinc-300">
              <input
                type="checkbox"
                checked={skipEmpty}
                onChange={(e) => setSkipEmpty(e.target.checked)}
              />
              Skip Transparent Cells
            </label>
            <label className="flex items-center gap-1 text-zinc-300">
              Frame ms
              <input
                type="number"
                min={10}
                value={durationMs}
                onChange={(e) => setDurationMs(Number(e.target.value) || 100)}
                className="w-16 bg-zinc-950 border border-zinc-700 rounded px-1.5 py-0.5 font-mono text-zinc-100"
              />
            </label>
          </div>

          {errorMsg && (
            <div className="p-2 rounded bg-red-950/60 border border-red-500/40 text-red-200">
              {errorMsg}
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
            type="submit"
            className="px-3.5 py-1.5 rounded bg-indigo-600 hover:bg-indigo-500 text-white font-medium"
          >
            Slice into Frames
          </button>
        </div>
      </form>
    </div>
  );
};
