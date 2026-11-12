import { type FC, useCallback, useEffect, useRef, useState } from 'hono/jsx/dom';
import { Maximize2, Minus, Plus, SunMoon } from './icons';
import type { SpriteTabSession, ToolSettings } from '../wasm/engineClient';

interface CanvasViewportProps {
  session: SpriteTabSession;
  revision: number;
  settings: ToolSettings;
  fxPreviewRgba: Uint8Array | null;
  checkerboard: 'dark' | 'light';
  zoom: number;
  pan: { x: number; y: number };
  onZoomChange: (zoom: number) => void;
  onPanChange: (pan: { x: number; y: number }) => void;
  onFitRequest: () => void;
  onToggleCheckerboard: () => void;
  onPickColor: (hex: string, secondary: boolean) => void;
  onNotify?: (msg: string) => void;
}

export const CanvasViewport: FC<CanvasViewportProps> = ({
  session,
  revision,
  settings,
  fxPreviewRgba,
  checkerboard,
  zoom,
  pan,
  onZoomChange,
  onPanChange,
  onFitRequest,
  onToggleCheckerboard,
  onPickColor,
  onNotify,
}) => {
  const containerRef = useRef<HTMLDivElement | null>(null);
  const canvasRef = useRef<HTMLCanvasElement | null>(null);
  const offscreenCanvasRef = useRef<HTMLCanvasElement | null>(null);

  const [hoverPixel, setHoverPixel] = useState<{ x: number; y: number } | null>(null);
  const [spacePressed, setSpacePressed] = useState(false);
  const [antsPhase, setAntsPhase] = useState(0);

  const isDrawingRef = useRef(false);
  const isPanningRef = useRef(false);
  const panOriginRef = useRef<{ clientX: number; clientY: number; panX: number; panY: number }>({
    clientX: 0,
    clientY: 0,
    panX: 0,
    panY: 0,
  });

  const { state } = session;

  useEffect(() => {
    if (!state.selection.active) {
      return;
    }
    const id = window.setInterval(() => {
      setAntsPhase((p) => (p + 1) % 12);
    }, 110);
    return () => window.clearInterval(id);
  }, [state.selection.active]);

  useEffect(() => {
    const nonTextTypes = new Set([
      'range',
      'checkbox',
      'radio',
      'color',
      'file',
      'button',
      'submit',
      'reset',
    ]);
    const onDown = (e: KeyboardEvent) => {
      const target = e.target;
      const isTextEditable =
        target instanceof HTMLTextAreaElement ||
        (target instanceof HTMLElement && target.isContentEditable) ||
        (target instanceof HTMLInputElement && !nonTextTypes.has(target.type.toLowerCase()));
      if (e.code === 'Space' && !isTextEditable && !document.querySelector('[role="dialog"]')) {
        if (target instanceof HTMLSelectElement) {
          return;
        }
        e.preventDefault();
        setSpacePressed(true);
      }
    };
    const onUp = (e: KeyboardEvent) => {
      if (e.code === 'Space') {
        setSpacePressed(false);
      }
    };
    const onBlur = () => {
      setSpacePressed(false);
    };
    window.addEventListener('keydown', onDown);
    window.addEventListener('keyup', onUp);
    window.addEventListener('blur', onBlur);
    return () => {
      window.removeEventListener('keydown', onDown);
      window.removeEventListener('keyup', onUp);
      window.removeEventListener('blur', onBlur);
    };
  }, []);

  const getSpriteOriginCss = useCallback(
    (viewWidth: number, viewHeight: number) => {
      const originX = Math.floor((viewWidth - state.width * zoom) / 2 + pan.x);
      const originY = Math.floor((viewHeight - state.height * zoom) / 2 + pan.y);
      return { originX, originY };
    },
    [state.width, state.height, zoom, pan.x, pan.y]
  );

  const clientToSpriteCoords = useCallback(
    (clientX: number, clientY: number): { x: number; y: number } => {
      const el = canvasRef.current;
      if (!el) return { x: 0, y: 0 };
      const rect = el.getBoundingClientRect();
      const { originX, originY } = getSpriteOriginCss(rect.width, rect.height);
      const sx = Math.floor((clientX - rect.left - originX) / zoom);
      const sy = Math.floor((clientY - rect.top - originY) / zoom);
      return { x: sx, y: sy };
    },
    [getSpriteOriginCss, zoom]
  );

  const drawViewport = useCallback(() => {
    const canvas = canvasRef.current;
    const container = containerRef.current;
    if (!canvas || !container) return;

    const cssW = container.clientWidth;
    const cssH = container.clientHeight;
    if (cssW <= 0 || cssH <= 0) return;

    const dpr = window.devicePixelRatio || 1;
    const targetW = Math.round(cssW * dpr);
    const targetH = Math.round(cssH * dpr);
    if (canvas.width !== targetW || canvas.height !== targetH) {
      canvas.width = targetW;
      canvas.height = targetH;
    }

    const ctx = canvas.getContext('2d');
    if (!ctx) return;

    ctx.save();
    ctx.scale(dpr, dpr);
    ctx.imageSmoothingEnabled = false;

    ctx.fillStyle = '#0c0c0f';
    ctx.fillRect(0, 0, cssW, cssH);

    const { originX, originY } = getSpriteOriginCss(cssW, cssH);
    const spriteCssW = state.width * zoom;
    const spriteCssH = state.height * zoom;

    if (!offscreenCanvasRef.current) {
      offscreenCanvasRef.current = document.createElement('canvas');
    }
    const off = offscreenCanvasRef.current;
    if (off.width !== state.width || off.height !== state.height) {
      off.width = state.width;
      off.height = state.height;
    }
    const offCtx = off.getContext('2d');
    if (offCtx && state.width > 0 && state.height > 0) {
      const expectedLen = state.width * state.height * 4;
      const rgbaBytes =
        fxPreviewRgba && fxPreviewRgba.byteLength === expectedLen
          ? fxPreviewRgba
          : session.renderViewportRgba(true);
      if (rgbaBytes.byteLength === expectedLen) {
        const clamped = new Uint8ClampedArray(expectedLen);
        clamped.set(rgbaBytes);
        const imgData = new ImageData(clamped, state.width, state.height);
        offCtx.putImageData(imgData, 0, 0);
      }
    }

    const checkTile = Math.max(4, Math.min(16, Math.round(zoom)));
    const c1 = checkerboard === 'dark' ? '#18181b' : '#e4e4e7';
    const c2 = checkerboard === 'dark' ? '#27272a' : '#cbd5e1';

    ctx.save();
    ctx.beginPath();
    ctx.rect(originX, originY, spriteCssW, spriteCssH);
    ctx.clip();
    ctx.fillStyle = c1;
    ctx.fillRect(originX, originY, spriteCssW, spriteCssH);
    ctx.fillStyle = c2;
    for (let cy = 0; cy < spriteCssH; cy += checkTile) {
      const rowOdd = Math.floor(cy / checkTile) % 2;
      for (let cx = rowOdd * checkTile; cx < spriteCssW; cx += checkTile * 2) {
        ctx.fillRect(originX + cx, originY + cy, checkTile, checkTile);
      }
    }
    ctx.restore();

    if (state.tiledMode !== 'none') {
      const txList =
        state.tiledMode === 'x' || state.tiledMode === 'both' ? [-1, 0, 1] : [0];
      const tyList =
        state.tiledMode === 'y' || state.tiledMode === 'both' ? [-1, 0, 1] : [0];
      ctx.save();
      ctx.globalAlpha = 0.55;
      ctx.imageSmoothingEnabled = false;
      for (const ty of tyList) {
        for (const tx of txList) {
          if (tx === 0 && ty === 0) continue;
          const gx = originX + tx * spriteCssW;
          const gy = originY + ty * spriteCssH;
          ctx.drawImage(off, gx, gy, spriteCssW, spriteCssH);
          ctx.strokeStyle = 'rgba(99, 102, 241, 0.25)';
          ctx.lineWidth = 1;
          ctx.strokeRect(gx + 0.5, gy + 0.5, spriteCssW - 1, spriteCssH - 1);
        }
      }
      ctx.restore();
    }

    ctx.imageSmoothingEnabled = false;
    ctx.drawImage(off, originX, originY, spriteCssW, spriteCssH);

    if (state.grid.pixelGridVisible && zoom >= 8) {
      ctx.save();
      ctx.strokeStyle =
        checkerboard === 'dark' ? 'rgba(255,255,255,0.08)' : 'rgba(0,0,0,0.12)';
      ctx.lineWidth = 1;
      ctx.beginPath();
      for (let x = 1; x < state.width; x++) {
        const lx = Math.round(originX + x * zoom) + 0.5;
        ctx.moveTo(lx, originY);
        ctx.lineTo(lx, originY + spriteCssH);
      }
      for (let y = 1; y < state.height; y++) {
        const ly = Math.round(originY + y * zoom) + 0.5;
        ctx.moveTo(originX, ly);
        ctx.lineTo(originX + spriteCssW, ly);
      }
      ctx.stroke();
      ctx.restore();
    }

    if (state.grid.tileGridVisible) {
      const gw = Math.max(1, state.grid.gridWidth);
      const gh = Math.max(1, state.grid.gridHeight);
      ctx.save();
      ctx.strokeStyle = 'rgba(99, 102, 241, 0.5)';
      ctx.lineWidth = 1;
      ctx.beginPath();
      for (let x = state.grid.offsetX % gw; x <= state.width; x += gw) {
        if (x < 0 || x > state.width) continue;
        const lx = Math.round(originX + x * zoom) + 0.5;
        ctx.moveTo(lx, originY);
        ctx.lineTo(lx, originY + spriteCssH);
      }
      for (let y = state.grid.offsetY % gh; y <= state.height; y += gh) {
        if (y < 0 || y > state.height) continue;
        const ly = Math.round(originY + y * zoom) + 0.5;
        ctx.moveTo(originX, ly);
        ctx.lineTo(originX + spriteCssW, ly);
      }
      ctx.stroke();
      ctx.restore();
    }

    if (state.symmetry.horizontal || state.symmetry.vertical || state.symmetry.diagonal) {
      ctx.save();
      ctx.strokeStyle = '#22d3ee';
      ctx.lineWidth = 1.5;
      ctx.setLineDash([5, 4]);
      if (state.symmetry.horizontal) {
        const ax = originX + state.symmetry.xAxis * zoom;
        ctx.beginPath();
        ctx.moveTo(ax, originY - 8);
        ctx.lineTo(ax, originY + spriteCssH + 8);
        ctx.stroke();
      }
      if (state.symmetry.vertical) {
        const ay = originY + state.symmetry.yAxis * zoom;
        ctx.beginPath();
        ctx.moveTo(originX - 8, ay);
        ctx.lineTo(originX + spriteCssW + 8, ay);
        ctx.stroke();
      }
      if (state.symmetry.diagonal) {
        ctx.beginPath();
        ctx.moveTo(originX, originY);
        ctx.lineTo(originX + spriteCssW, originY + spriteCssH);
        ctx.stroke();
      }
      ctx.restore();
    }

    for (const slice of state.slices) {
      const sx = originX + slice.x * zoom;
      const sy = originY + slice.y * zoom;
      const sw = slice.width * zoom;
      const sh = slice.height * zoom;

      ctx.save();
      ctx.strokeStyle = slice.color || '#38bdf8';
      ctx.lineWidth = 1.5;
      ctx.strokeRect(sx + 0.5, sy + 0.5, sw, sh);

      if (slice.center) {
        const [cx, cy, cw, ch] = slice.center;
        ctx.setLineDash([3, 3]);
        ctx.strokeRect(sx + cx * zoom + 0.5, sy + cy * zoom + 0.5, cw * zoom, ch * zoom);
        ctx.setLineDash([]);
      }

      ctx.fillStyle = slice.color || '#38bdf8';
      ctx.font = '10px ui-monospace, monospace';
      ctx.fillText(slice.name, sx + 3, sy - 3);
      ctx.restore();
    }

    if (state.selection.active && state.selection.segments.length > 0) {
      ctx.save();
      ctx.lineWidth = 1.25;
      ctx.beginPath();
      for (const [x1, y1, x2, y2] of state.selection.segments) {
        ctx.moveTo(originX + x1 * zoom, originY + y1 * zoom);
        ctx.lineTo(originX + x2 * zoom, originY + y2 * zoom);
      }
      ctx.strokeStyle = '#09090b';
      ctx.stroke();

      ctx.setLineDash([4, 4]);
      ctx.lineDashOffset = -antsPhase;
      ctx.strokeStyle = '#ffffff';
      ctx.stroke();
      ctx.restore();
    }

    if (state.floating) {
      const fl = state.floating;
      const fx = originX + fl.x * zoom;
      const fy = originY + fl.y * zoom;
      const fw = fl.width * fl.scaleX * zoom;
      const fh = fl.height * fl.scaleY * zoom;
      ctx.save();
      ctx.strokeStyle = '#818cf8';
      ctx.lineWidth = 1.5;
      ctx.setLineDash([4, 3]);
      ctx.strokeRect(fx, fy, fw, fh);
      ctx.restore();
    }

    ctx.strokeStyle = '#3f3f46';
    ctx.lineWidth = 1;
    ctx.strokeRect(originX - 0.5, originY - 0.5, spriteCssW + 1, spriteCssH + 1);

    if (
      hoverPixel &&
      hoverPixel.x >= 0 &&
      hoverPixel.y >= 0 &&
      hoverPixel.x < state.width &&
      hoverPixel.y < state.height &&
      settings.tool !== 'hand'
    ) {
      const bSize = [
        'pencil',
        'eraser',
        'color_replacer',
        'shading',
        'spray',
        'jumble',
        'blur',
      ].includes(settings.tool)
        ? settings.brushSize
        : 1;
      const half = Math.floor(bSize / 2);
      const bx = originX + (hoverPixel.x - half) * zoom;
      const by = originY + (hoverPixel.y - half) * zoom;
      const bw = bSize * zoom;
      ctx.save();
      ctx.strokeStyle = 'rgba(255, 255, 255, 0.85)';
      ctx.lineWidth = 1;
      ctx.strokeRect(bx + 0.5, by + 0.5, Math.max(1, bw - 1), Math.max(1, bw - 1));
      ctx.restore();
    }

    ctx.restore();
  }, [
    antsPhase,
    checkerboard,
    fxPreviewRgba,
    getSpriteOriginCss,
    hoverPixel,
    revision,
    session,
    settings.brushSize,
    settings.tool,
    state,
    zoom,
  ]);

  useEffect(() => {
    drawViewport();
  }, [drawViewport]);

  useEffect(() => {
    const container = containerRef.current;
    if (!container || typeof ResizeObserver === 'undefined') return;
    const ro = new ResizeObserver(() => drawViewport());
    ro.observe(container);
    return () => ro.disconnect();
  }, [drawViewport]);

  const handlePointerDown = (e: PointerEvent) => {
    const target = e.currentTarget as HTMLCanvasElement;
    if (typeof target.setPointerCapture === 'function') {
      target.setPointerCapture(e.pointerId);
    }

    if (e.button === 1 || spacePressed || settings.tool === 'hand') {
      isPanningRef.current = true;
      panOriginRef.current = {
        clientX: e.clientX,
        clientY: e.clientY,
        panX: pan.x,
        panY: pan.y,
      };
      return;
    }

    const { x, y } = clientToSpriteCoords(e.clientX, e.clientY);
    const useSecondary = e.button === 2;

    if (e.altKey || settings.tool === 'eyedropper') {
      const hex = session.sampleColor(x, y, settings.eyedropperMerged);
      onPickColor(hex, useSecondary);
      return;
    }

    try {
      isDrawingRef.current = true;
      session.pointerDown(x, y, { ...settings, useSecondary }, e.shiftKey);
    } catch (err) {
      isDrawingRef.current = false;
      if (typeof target.hasPointerCapture === 'function' && target.hasPointerCapture(e.pointerId)) {
        target.releasePointerCapture(e.pointerId);
      }
      onNotify?.(err instanceof Error ? err.message : String(err));
    }
  };

  const handlePointerMove = (e: PointerEvent) => {
    if (isPanningRef.current) {
      const dx = e.clientX - panOriginRef.current.clientX;
      const dy = e.clientY - panOriginRef.current.clientY;
      onPanChange({
        x: panOriginRef.current.panX + dx,
        y: panOriginRef.current.panY + dy,
      });
      return;
    }

    const pt = clientToSpriteCoords(e.clientX, e.clientY);
    setHoverPixel(pt);

    if (isDrawingRef.current) {
      try {
        session.pointerMove(pt.x, pt.y, e.shiftKey);
      } catch (err) {
        isDrawingRef.current = false;
        onNotify?.(err instanceof Error ? err.message : String(err));
      }
    }
  };

  const handlePointerUp = (e: PointerEvent) => {
    const target = e.currentTarget as HTMLCanvasElement;
    const wasPanning = isPanningRef.current;
    const wasDrawing = isDrawingRef.current;
    isPanningRef.current = false;
    isDrawingRef.current = false;

    if (typeof target.hasPointerCapture === 'function' && target.hasPointerCapture(e.pointerId)) {
      target.releasePointerCapture(e.pointerId);
    }
    if (wasPanning) {
      return;
    }
    if (wasDrawing) {
      try {
        session.pointerUp();
      } catch (err) {
        onNotify?.(err instanceof Error ? err.message : String(err));
      }
    }
  };

  const handlePointerCancel = (e: PointerEvent) => {
    const target = e.currentTarget as HTMLCanvasElement;
    const wasDrawing = isDrawingRef.current;
    isPanningRef.current = false;
    isDrawingRef.current = false;

    if (typeof target.hasPointerCapture === 'function' && target.hasPointerCapture(e.pointerId)) {
      target.releasePointerCapture(e.pointerId);
    }
    if (wasDrawing) {
      try {
        session.pointerUp();
      } catch (err) {
        onNotify?.(err instanceof Error ? err.message : String(err));
      }
    }
  };

  const handleWheel = (e: WheelEvent) => {
    e.preventDefault();
    const el = canvasRef.current;
    if (!el) return;
    const rect = el.getBoundingClientRect();
    const cursorX = e.clientX - rect.left;
    const cursorY = e.clientY - rect.top;

    const factor = e.deltaY < 0 ? 1.2 : 1 / 1.2;
    const nextZoom = Math.max(1, Math.min(64, Math.round(zoom * factor * 10) / 10));
    if (nextZoom === zoom) return;

    const { originX, originY } = getSpriteOriginCss(rect.width, rect.height);
    const spriteFocusX = (cursorX - originX) / zoom;
    const spriteFocusY = (cursorY - originY) / zoom;

    const newOriginX = cursorX - spriteFocusX * nextZoom;
    const newOriginY = cursorY - spriteFocusY * nextZoom;
    const centeredOriginX = (rect.width - state.width * nextZoom) / 2;
    const centeredOriginY = (rect.height - state.height * nextZoom) / 2;

    onZoomChange(nextZoom);
    onPanChange({
      x: newOriginX - centeredOriginX,
      y: newOriginY - centeredOriginY,
    });
  };

  return (
    <div
      ref={containerRef}
      className="relative flex-1 min-w-0 min-h-0 bg-zinc-950 overflow-hidden select-none"
    >
      <canvas
        ref={canvasRef}
        data-testid="sprite-canvas"
        onContextMenu={(e) => e.preventDefault()}
        onPointerDown={handlePointerDown}
        onPointerMove={handlePointerMove}
        onPointerUp={handlePointerUp}
        onPointerCancel={handlePointerCancel}
        onLostPointerCapture={handlePointerCancel}
        onPointerLeave={() => setHoverPixel(null)}
        onWheel={handleWheel}
        className={`w-full h-full block pixelated ${
          spacePressed || settings.tool === 'hand' ? 'cursor-grab' : 'cursor-crosshair'
        }`}
      />

      <div className="absolute bottom-3 left-3 right-3 flex items-center justify-between pointer-events-none">
        <div className="pointer-events-auto flex items-center gap-2.5 px-2.5 py-1 rounded-full bg-zinc-900/90 backdrop-blur-md border border-zinc-800 text-[11px] font-mono text-zinc-300 shadow-lg">
          <span data-testid="canvas-dimensions-readout" className="text-zinc-200 font-semibold">
            {state.width}×{state.height}
          </span>
          <span className="text-zinc-600">|</span>
          <span className="tabular-nums min-w-18">
            {hoverPixel ? `X:${hoverPixel.x} Y:${hoverPixel.y}` : 'X:-- Y:--'}
          </span>
          {state.selection.bounds && (
            <>
              <span className="text-zinc-600">|</span>
              <span className="text-indigo-300 tabular-nums">
                Sel {state.selection.bounds[2]}×{state.selection.bounds[3]}
              </span>
            </>
          )}
        </div>

        <div className="pointer-events-auto flex items-center gap-1 px-1.5 py-1 rounded-full bg-zinc-900/90 backdrop-blur-md border border-zinc-800 text-[11px] font-mono text-zinc-300 shadow-lg">
          <button
            type="button"
            title="Toggle Dark/Light Transparency Checkerboard"
            onClick={onToggleCheckerboard}
            className="p-1 rounded-full hover:bg-zinc-800 text-zinc-400 hover:text-zinc-100"
          >
            <SunMoon className="w-3.5 h-3.5" />
          </button>
          <button
            type="button"
            aria-label="Zoom Out"
            onClick={() => onZoomChange(Math.max(1, Math.floor(zoom / 1.5)))}
            className="p-1 rounded-full hover:bg-zinc-800 text-zinc-400 hover:text-zinc-100"
          >
            <Minus className="w-3 h-3" />
          </button>
          <button
            type="button"
            onClick={onFitRequest}
            title="Fit Canvas (0)"
            className="px-1.5 py-0.5 rounded hover:bg-zinc-800 text-zinc-200 tabular-nums"
          >
            {Math.round(zoom * 100)}%
          </button>
          <button
            type="button"
            aria-label="Zoom In"
            onClick={() => onZoomChange(Math.min(64, Math.ceil(zoom * 1.5)))}
            className="p-1 rounded-full hover:bg-zinc-800 text-zinc-400 hover:text-zinc-100"
          >
            <Plus className="w-3 h-3" />
          </button>
          <button
            type="button"
            title="Fit in Viewport"
            onClick={onFitRequest}
            className="p-1 rounded-full hover:bg-zinc-800 text-zinc-400 hover:text-zinc-100"
          >
            <Maximize2 className="w-3 h-3" />
          </button>
        </div>
      </div>
    </div>
  );
};
