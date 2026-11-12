import { type FC, useEffect, useMemo, useState } from 'hono/jsx/dom';
import { Check, Copy, Download, X } from '../icons';
import type { SpriteTabSession, SpritesheetExportRequest } from '../../wasm/engineClient';
import {
  bytesToObjectUrl,
  downloadBinaryFile,
  downloadTextFile,
  sanitizeFilename,
} from '../../utils/fileDownload';

interface ExportModalProps {
  session: SpriteTabSession;
  onClose: () => void;
}

type ExportTab = 'spritesheet' | 'aseprite' | 'gif' | 'png' | 'svg';

export const ExportModal: FC<ExportModalProps> = ({ session, onClose }) => {
  const [tab, setTab] = useState<ExportTab>('spritesheet');
  const [scale, setScale] = useState(2);
  const [copiedJson, setCopiedJson] = useState(false);
  const [exportError, setExportError] = useState<string | null>(null);

  // Sprite Sheet options
  const [layout, setLayout] = useState<SpritesheetExportRequest['layout']>('horizontal');
  const [columnsOrRows, setColumnsOrRows] = useState(4);
  const [jsonFormat, setJsonFormat] = useState<'Hash' | 'Array'>('Hash');
  const [trim, setTrim] = useState(false);
  const [borderPadding, setBorderPadding] = useState(0);
  const [shapePadding, setShapePadding] = useState(0);
  const [extrude, setExtrude] = useState(false);
  const [tagId, setTagId] = useState<number | null>(null);

  const baseName = sanitizeFilename(session.state.name);

  const sheetResult = useMemo(() => {
    if (tab !== 'spritesheet') return null;
    try {
      return session.exportSpritesheet({
        layout,
        columnsOrRows,
        jsonFormat,
        trim,
        borderPadding,
        shapePadding,
        extrude,
        scale,
        tagId,
      });
    } catch {
      return null;
    }
  }, [
    borderPadding,
    columnsOrRows,
    extrude,
    jsonFormat,
    layout,
    scale,
    session,
    shapePadding,
    tab,
    tagId,
    trim,
  ]);

  const [previewUrl, setPreviewUrl] = useState<string | null>(null);

  useEffect(() => {
    let url: string | null = null;
    try {
      if (tab === 'spritesheet' && sheetResult) {
        url = bytesToObjectUrl(sheetResult.pngBytes, 'image/png');
      } else if (tab === 'gif') {
        const gifBytes = session.exportGif(scale, true, tagId);
        url = bytesToObjectUrl(gifBytes, 'image/gif');
      } else if (tab === 'png') {
        const pngBytes = session.exportPng(session.state.activeFrame, scale);
        url = bytesToObjectUrl(pngBytes, 'image/png');
      }
    } catch {
      url = null;
    }
    setPreviewUrl(url);
    return () => {
      if (url) URL.revokeObjectURL(url);
    };
  }, [scale, session, sheetResult, tab, tagId]);

  return (
    <div className="fixed inset-0 bg-black/75 backdrop-blur-xs flex items-center justify-center z-50 p-4">
      <div
        data-testid="export-modal"
        className="w-full max-w-3xl rounded-xl bg-zinc-900 border border-zinc-700 shadow-2xl overflow-hidden flex flex-col max-h-[88vh] text-xs"
      >
        {/* Header */}
        <div className="px-4 py-3 border-b border-zinc-800 flex items-center justify-between">
          <div>
            <h2 className="text-sm font-semibold text-zinc-100">Export Center</h2>
            <p className="text-[11px] text-zinc-400">
              100% client-side Rust WASM encoders — zero server upload
            </p>
          </div>
          <button
            type="button"
            onClick={onClose}
            className="p-1 rounded hover:bg-zinc-800 text-zinc-400"
          >
            <X className="w-4 h-4" />
          </button>
        </div>

        {/* Format Tabs */}
        <div className="flex border-b border-zinc-800 bg-zinc-950 px-3 pt-2 gap-1 shrink-0">
          {(
            [
              ['spritesheet', 'Sprite Sheet + JSON'],
              ['aseprite', 'Aseprite (.aseprite)'],
              ['gif', 'Animated GIF'],
              ['png', 'PNG Frame'],
              ['svg', 'Crisp Vector SVG'],
            ] as Array<[ExportTab, string]>
          ).map(([id, label]) => (
            <button
              key={id}
              type="button"
              data-testid={`export-tab-${id}`}
              onClick={() => setTab(id)}
              className={`px-3 py-1.5 rounded-t-md font-medium border-b-2 transition-colors ${
                tab === id
                  ? 'bg-zinc-900 border-indigo-500 text-zinc-100'
                  : 'border-transparent text-zinc-400 hover:text-zinc-200'
              }`}
            >
              {label}
            </button>
          ))}
        </div>

        {/* Body */}
        <div className="p-4 flex-1 min-h-0 overflow-y-auto grid grid-cols-1 md:grid-cols-2 gap-4">
          {/* Left Settings Column */}
          <div className="flex flex-col gap-3">
            {tab !== 'aseprite' && (
              <label className="flex flex-col gap-1 text-zinc-300">
                Pixel Scale Factor
                <select
                  value={scale}
                  onChange={(e: Event) =>
                    setScale(Number((e.currentTarget as HTMLSelectElement).value))
                  }
                  className="bg-zinc-950 border border-zinc-700 rounded px-2 py-1.5 text-zinc-100"
                >
                  {[1, 2, 4, 8, 16].map((s) => (
                    <option key={s} value={s}>
                      {s}× ({session.state.width * s}×{session.state.height * s} px)
                    </option>
                  ))}
                </select>
              </label>
            )}

            {(tab === 'spritesheet' || tab === 'gif') && (
              <label className="flex flex-col gap-1 text-zinc-300">
                Animation Tag Filter
                <select
                  value={tagId ?? ''}
                  onChange={(e: Event) => {
                    const val = (e.currentTarget as HTMLSelectElement).value;
                    setTagId(val ? Number(val) : null);
                  }}
                  className="bg-zinc-950 border border-zinc-700 rounded px-2 py-1.5 text-zinc-100"
                >
                  <option value="">All Frames ({session.state.frames.length})</option>
                  {session.state.tags.map((t) => (
                    <option key={t.id} value={t.id}>
                      {t.name} ({t.from + 1}–{t.to + 1})
                    </option>
                  ))}
                </select>
              </label>
            )}

            {tab === 'spritesheet' && (
              <>
                <div className="grid grid-cols-2 gap-2.5">
                  <label className="flex flex-col gap-1 text-zinc-300">
                    Sheet Layout
                    <select
                      value={layout}
                      onChange={(e: Event) =>
                        setLayout(
                          (e.currentTarget as HTMLSelectElement)
                            .value as SpritesheetExportRequest['layout']
                        )
                      }
                      className="bg-zinc-950 border border-zinc-700 rounded px-2 py-1.5 text-zinc-100"
                    >
                      <option value="horizontal">Horizontal Strip</option>
                      <option value="vertical">Vertical Strip</option>
                      <option value="rows">Grid by Columns</option>
                      <option value="columns">Grid by Rows</option>
                      <option value="packed">Shelf Packed Atlas</option>
                    </select>
                  </label>
                  <label className="flex flex-col gap-1 text-zinc-300">
                    JSON Schema
                    <select
                      value={jsonFormat}
                      onChange={(e: Event) =>
                        setJsonFormat(
                          (e.currentTarget as HTMLSelectElement).value as 'Hash' | 'Array'
                        )
                      }
                      className="bg-zinc-950 border border-zinc-700 rounded px-2 py-1.5 text-zinc-100"
                    >
                      <option value="Hash">Aseprite JSON Hash</option>
                      <option value="Array">Aseprite JSON Array</option>
                    </select>
                  </label>
                </div>

                {(layout === 'rows' || layout === 'columns') && (
                  <label className="flex flex-col gap-1 text-zinc-300">
                    {layout === 'rows' ? 'Columns Count' : 'Rows Count'}
                    <input
                      type="number"
                      min={1}
                      max={64}
                      value={columnsOrRows}
                      onChange={(e: Event) =>
                        setColumnsOrRows(
                          Math.max(1, Number((e.currentTarget as HTMLInputElement).value) || 1)
                        )
                      }
                      className="bg-zinc-950 border border-zinc-700 rounded px-2 py-1 font-mono text-zinc-100"
                    />
                  </label>
                )}

                <div className="grid grid-cols-2 gap-2.5">
                  <label className="flex flex-col gap-1 text-zinc-300">
                    Border Padding (px)
                    <input
                      type="number"
                      min={0}
                      max={32}
                      value={borderPadding}
                      onChange={(e: Event) =>
                        setBorderPadding(
                          Math.max(0, Number((e.currentTarget as HTMLInputElement).value) || 0)
                        )
                      }
                      className="bg-zinc-950 border border-zinc-700 rounded px-2 py-1 font-mono text-zinc-100"
                    />
                  </label>
                  <label className="flex flex-col gap-1 text-zinc-300">
                    Shape Padding (px)
                    <input
                      type="number"
                      min={0}
                      max={32}
                      value={shapePadding}
                      onChange={(e: Event) =>
                        setShapePadding(
                          Math.max(0, Number((e.currentTarget as HTMLInputElement).value) || 0)
                        )
                      }
                      className="bg-zinc-950 border border-zinc-700 rounded px-2 py-1 font-mono text-zinc-100"
                    />
                  </label>
                </div>

                <div className="flex items-center gap-4 pt-1">
                  <label className="flex items-center gap-1.5 text-zinc-300">
                    <input
                      type="checkbox"
                      checked={trim}
                      onChange={(e: Event) =>
                        setTrim((e.currentTarget as HTMLInputElement).checked)
                      }
                    />
                    Trim Transparent Cels
                  </label>
                  <label className="flex items-center gap-1.5 text-zinc-300">
                    <input
                      type="checkbox"
                      checked={extrude}
                      onChange={(e: Event) =>
                        setExtrude((e.currentTarget as HTMLInputElement).checked)
                      }
                    />
                    Extrude Edges (1px)
                  </label>
                </div>
              </>
            )}

            {tab === 'aseprite' && (
              <div className="p-3 rounded-lg bg-zinc-950 border border-zinc-800 flex flex-col gap-2 text-zinc-300 leading-relaxed">
                <p>
                  Exports a genuine <strong>Aseprite v1.3 binary (`.aseprite`)</strong> containing
                  all layers, groups, blend modes, cels, linked cels, palettes, frame durations,
                  tags, 9-slices, and tilesets.
                </p>
                <div className="flex gap-2 pt-1">
                  <button
                    type="button"
                    data-testid="download-aseprite-btn"
                    onClick={() => {
                      try {
                        setExportError(null);
                        downloadBinaryFile(
                          `${baseName}.aseprite`,
                          session.exportAseprite(),
                          'application/octet-stream'
                        );
                        session.markSaved();
                      } catch (err) {
                        setExportError(err instanceof Error ? err.message : String(err));
                      }
                    }}
                    className="px-3 py-1.5 rounded-md bg-indigo-600 hover:bg-indigo-500 text-white font-medium flex items-center gap-1.5"
                  >
                    <Download className="w-3.5 h-3.5" /> Download .aseprite
                  </button>
                  <button
                    type="button"
                    onClick={() => {
                      try {
                        setExportError(null);
                        downloadBinaryFile(
                          `${baseName}.spritestudio`,
                          session.saveProjectBytes(),
                          'application/octet-stream'
                        );
                        session.markSaved();
                      } catch (err) {
                        setExportError(err instanceof Error ? err.message : String(err));
                      }
                    }}
                    className="px-3 py-1.5 rounded-md bg-zinc-800 hover:bg-zinc-700 text-zinc-200 flex items-center gap-1.5"
                  >
                    <Download className="w-3.5 h-3.5" /> .spritestudio
                  </button>
                </div>
              </div>
            )}

            {tab === 'svg' && (
              <div className="p-3 rounded-lg bg-zinc-950 border border-zinc-800 flex flex-col gap-2 text-zinc-300">
                <p>
                  Generates a crisp, run-length optimized `&lt;rect&gt;` SVG with
                  `shape-rendering=&quot;crispEdges&quot;` for infinite resolution scaling.
                </p>
                <button
                  type="button"
                  data-testid="download-svg-btn"
                  onClick={() =>
                    downloadTextFile(
                      `${baseName}-frame-${session.state.activeFrame + 1}.svg`,
                      session.exportSvg(session.state.activeFrame, scale),
                      'image/svg+xml;charset=utf-8'
                    )
                  }
                  className="self-start px-3 py-1.5 rounded-md bg-indigo-600 hover:bg-indigo-500 text-white font-medium flex items-center gap-1.5"
                >
                  <Download className="w-3.5 h-3.5" /> Download Crisp .svg
                </button>
              </div>
            )}
          </div>

          {/* Right Live Output Preview Column */}
          <div className="flex flex-col gap-2.5">
            {previewUrl && (
              <div className="h-44 rounded-lg border border-zinc-800 checkerboard-dark flex items-center justify-center overflow-auto p-3">
                <img
                  src={previewUrl}
                  alt="Export Preview"
                  className="max-w-full max-h-full object-contain pixelated"
                />
              </div>
            )}

            {tab === 'spritesheet' && sheetResult && (
              <>
                <div className="flex items-center justify-between text-[11px] text-zinc-400">
                  <span>
                    Atlas Size: {sheetResult.width}×{sheetResult.height} px
                  </span>
                  <button
                    type="button"
                    onClick={() => {
                      void navigator.clipboard?.writeText(sheetResult.metadataJson);
                      setCopiedJson(true);
                      setTimeout(() => setCopiedJson(false), 1500);
                    }}
                    className="text-indigo-400 hover:text-indigo-300 flex items-center gap-1"
                  >
                    {copiedJson ? <Check className="w-3 h-3" /> : <Copy className="w-3 h-3" />}
                    {copiedJson ? 'Copied JSON' : 'Copy JSON'}
                  </button>
                </div>
                <pre className="h-28 rounded bg-zinc-950 border border-zinc-800 p-2 font-mono text-[10px] text-zinc-300 overflow-auto">
                  {sheetResult.metadataJson}
                </pre>
                <div className="flex gap-2">
                  <button
                    type="button"
                    data-testid="download-spritesheet-png-btn"
                    onClick={() =>
                      downloadBinaryFile(
                        `${baseName}-sheet.png`,
                        sheetResult.pngBytes,
                        'image/png'
                      )
                    }
                    className="flex-1 py-1.5 rounded-md bg-indigo-600 hover:bg-indigo-500 text-white font-medium flex items-center justify-center gap-1.5"
                  >
                    <Download className="w-3.5 h-3.5" /> Download Atlas PNG
                  </button>
                  <button
                    type="button"
                    data-testid="download-spritesheet-json-btn"
                    onClick={() =>
                      downloadTextFile(
                        `${baseName}-sheet.json`,
                        sheetResult.metadataJson,
                        'application/json;charset=utf-8'
                      )
                    }
                    className="flex-1 py-1.5 rounded-md bg-zinc-800 hover:bg-zinc-700 text-zinc-100 font-medium flex items-center justify-center gap-1.5"
                  >
                    <Download className="w-3.5 h-3.5" /> Download Atlas JSON
                  </button>
                </div>
              </>
            )}

            {exportError && (
              <div className="p-2 rounded bg-red-950/60 border border-red-500/40 text-red-200 text-[11px]">
                {exportError}
              </div>
            )}

            {tab === 'gif' && (
              <button
                type="button"
                data-testid="download-gif-btn"
                onClick={() => {
                  try {
                    setExportError(null);
                    downloadBinaryFile(
                      `${baseName}.gif`,
                      session.exportGif(scale, true, tagId),
                      'image/gif'
                    );
                  } catch (err) {
                    setExportError(err instanceof Error ? err.message : String(err));
                  }
                }}
                className="py-2 rounded-md bg-indigo-600 hover:bg-indigo-500 text-white font-medium flex items-center justify-center gap-1.5"
              >
                <Download className="w-3.5 h-3.5" /> Download Animated GIF
              </button>
            )}

            {tab === 'png' && (
              <button
                type="button"
                data-testid="download-png-btn"
                onClick={() => {
                  try {
                    setExportError(null);
                    downloadBinaryFile(
                      `${baseName}-f${session.state.activeFrame + 1}.png`,
                      session.exportPng(session.state.activeFrame, scale),
                      'image/png'
                    );
                  } catch (err) {
                    setExportError(err instanceof Error ? err.message : String(err));
                  }
                }}
                className="py-2 rounded-md bg-indigo-600 hover:bg-indigo-500 text-white font-medium flex items-center justify-center gap-1.5"
              >
                <Download className="w-3.5 h-3.5" /> Download PNG Frame
              </button>
            )}
          </div>
        </div>
      </div>
    </div>
  );
};
