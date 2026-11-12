import initWasm, {
  color_harmonies_json,
  engine_version,
  generate_shading_ramp_json,
  type InitInput,
  WasmSpriteEngine,
} from './pkg/sprite_wasm.js';

export type ToolId =
  | 'pencil'
  | 'eraser'
  | 'color_replacer'
  | 'shading'
  | 'spray'
  | 'eyedropper'
  | 'bucket'
  | 'gradient'
  | 'line'
  | 'curve'
  | 'rect'
  | 'filled_rect'
  | 'ellipse'
  | 'filled_ellipse'
  | 'contour'
  | 'jumble'
  | 'blur'
  | 'select_rect'
  | 'select_ellipse'
  | 'select_lasso'
  | 'magic_wand'
  | 'move'
  | 'slice'
  | 'tile_paint'
  | 'hand';

export type BrushShape = 'Circle' | 'Square' | 'SlashForward' | 'SlashBack';
export type InkMode =
  | 'Simple'
  | 'AlphaCompositing'
  | 'CopyColorAlpha'
  | 'LockAlpha'
  | 'Shading'
  | 'Eraser'
  | 'ColorReplacer';
export type GradientKind = 'Linear' | 'Radial';
export type DitherMatrix = 'None' | 'Bayer2x2' | 'Bayer4x4' | 'Bayer8x8' | 'Checkerboard';
export type SelectionMode = 'Replace' | 'Add' | 'Subtract' | 'Intersect';
export type TiledModeId = 'none' | 'x' | 'y' | 'both';
export type ColorModeId = 'rgba' | 'indexed' | 'grayscale';

export const ALL_BLEND_MODES = [
  'Normal',
  'Multiply',
  'Screen',
  'Overlay',
  'Darken',
  'Lighten',
  'ColorDodge',
  'ColorBurn',
  'HardLight',
  'SoftLight',
  'Difference',
  'Exclusion',
  'Hue',
  'Saturation',
  'Color',
  'Luminosity',
  'Addition',
  'Subtract',
  'Divide',
] as const;

export type BlendModeName = (typeof ALL_BLEND_MODES)[number];

export interface ToolSettings {
  tool: ToolId;
  brushSize: number;
  brushShape: BrushShape;
  pixelPerfect: boolean;
  ink: InkMode;
  primary: string;
  secondary: string;
  useSecondary: boolean;
  shadingRamp: string[];
  tolerance: number;
  contiguous: boolean;
  eightConnected: boolean;
  sampleAllLayers: boolean;
  stopAtGrid: boolean;
  gradientKind: GradientKind;
  dither: DitherMatrix;
  selectionMode: SelectionMode;
  sprayDensity: number;
  eyedropperMerged: boolean;
  tileIndex: number;
  tileFlipX: boolean;
  tileFlipY: boolean;
  tileFlipDiag: boolean;
}

export interface CelState {
  frame: number;
  kind: 'empty' | 'image' | 'linked' | 'tilemap';
  sourceFrame: number | null;
  opacity: number;
  zIndex: number;
  x: number;
  y: number;
  nonEmpty: boolean;
}

export interface LayerState {
  id: number;
  name: string;
  kind: 'image' | 'group' | 'tilemap' | 'reference';
  parentId: number | null;
  visible: boolean;
  locked: boolean;
  continuous: boolean;
  collapsed: boolean;
  opacity: number;
  blendMode: BlendModeName;
  tilesetId: number | null;
  cels: CelState[];
}

export interface FrameState {
  index: number;
  durationMs: number;
}

export interface TagState {
  id: number;
  name: string;
  from: number;
  to: number;
  direction: 'Forward' | 'Reverse' | 'PingPong' | 'PingPongReverse';
  color: string;
  repeat: number;
}

export interface SliceState {
  id: number;
  name: string;
  color: string;
  x: number;
  y: number;
  width: number;
  height: number;
  center: [number, number, number, number] | null;
  pivot: [number, number] | null;
}

export interface TilesetState {
  id: number;
  name: string;
  tileWidth: number;
  tileHeight: number;
  tileCount: number;
}

export interface FloatingState {
  x: number;
  y: number;
  width: number;
  height: number;
  scaleX: number;
  scaleY: number;
  angleDeg: number;
  algorithm: 'RotSprite' | 'Nearest';
}

export interface HistoryMeta {
  index: number;
  label: string;
  active: boolean;
}

export interface EngineState {
  name: string;
  width: number;
  height: number;
  colorMode: ColorModeId;
  pixelAspect: [number, number];
  activeLayerId: number;
  activeFrame: number;
  symmetry: {
    horizontal: boolean;
    vertical: boolean;
    diagonal: boolean;
    xAxis: number;
    yAxis: number;
  };
  tiledMode: TiledModeId;
  grid: {
    pixelGridVisible: boolean;
    tileGridVisible: boolean;
    snapToGrid: boolean;
    gridWidth: number;
    gridHeight: number;
    offsetX: number;
    offsetY: number;
  };
  onionSkin: {
    enabled: boolean;
    prevFrames: number;
    nextFrames: number;
    baseOpacity: number;
    tintMode: 'RedBlue' | 'Ghost';
    inFront: boolean;
  };
  palette: {
    name: string;
    colors: string[];
  };
  layers: LayerState[];
  frames: FrameState[];
  tags: TagState[];
  slices: SliceState[];
  tilesets: TilesetState[];
  selection: {
    active: boolean;
    bounds: [number, number, number, number] | null;
    segments: Array<[number, number, number, number]>;
  };
  floating: FloatingState | null;
  hasCustomStamp: boolean;
  canUndo: boolean;
  canRedo: boolean;
  historyIndex: number;
  history: HistoryMeta[];
}

export type FxRequest =
  | { type: 'brightness_contrast'; brightness: number; contrast: number }
  | { type: 'hsv'; hue_delta: number; sat_delta: number; val_delta: number }
  | { type: 'color_curve'; gamma: number }
  | { type: 'invert' }
  | { type: 'replace_color'; from: string; to: string; tolerance: number }
  | {
      type: 'outline';
      color: string;
      matrix: 'Cross4' | 'Square8' | 'Horizontal' | 'Vertical' | 'DropShadowBottomRight';
    }
  | { type: 'convolution'; preset: 'Blur' | 'Sharpen' | 'Emboss' | 'EdgeDetect' }
  | { type: 'despeckle' };

export interface SpritesheetExportRequest {
  layout: 'horizontal' | 'vertical' | 'rows' | 'columns' | 'packed';
  columnsOrRows: number;
  jsonFormat: 'Hash' | 'Array';
  trim: boolean;
  borderPadding: number;
  shapePadding: number;
  extrude: boolean;
  scale: number;
  tagId: number | null;
}

export interface SpritesheetExportResult {
  pngBytes: Uint8Array;
  metadataJson: string;
  width: number;
  height: number;
}

export interface ColorHarmonies {
  complementary: string[];
  triadic: string[];
  analogous: string[];
  splitComplementary: string[];
}

let wasmInitPromise: Promise<void> | null = null;
let wasmLoaded = false;
const wasmReadyListeners = new Set<() => void>();

export function onWasmReady(listener: () => void): () => void {
  if (wasmLoaded) {
    listener();
    return () => {};
  }
  wasmReadyListeners.add(listener);
  return () => {
    wasmReadyListeners.delete(listener);
  };
}

export async function ensureWasmInitialized(customInput?: InitInput): Promise<void> {
  if (!wasmInitPromise) {
    wasmInitPromise = (async () => {
      try {
        if (customInput !== undefined) {
          await initWasm({ module_or_path: customInput });
        } else {
          await initWasm();
        }
        wasmLoaded = true;
        for (const fn of wasmReadyListeners) {
          fn();
        }
        wasmReadyListeners.clear();
      } catch (err) {
        wasmInitPromise = null;
        throw err;
      }
    })();
  }
  return wasmInitPromise;
}

export function getEngineVersion(): string {
  return engine_version();
}

export function getShadingRamp(baseHex: string, steps = 7): string[] {
  return JSON.parse(generate_shading_ramp_json(baseHex, steps)) as string[];
}

export function getColorHarmonies(baseHex: string): ColorHarmonies {
  return JSON.parse(color_harmonies_json(baseHex)) as ColorHarmonies;
}

export function createDefaultToolSettings(): ToolSettings {
  return {
    tool: 'pencil',
    brushSize: 1,
    brushShape: 'Square',
    pixelPerfect: true,
    ink: 'Simple',
    primary: '#38BDF8FF',
    secondary: '#1E1B4BFF',
    useSecondary: false,
    shadingRamp: [],
    tolerance: 16,
    contiguous: true,
    eightConnected: false,
    sampleAllLayers: false,
    stopAtGrid: false,
    gradientKind: 'Linear',
    dither: 'Bayer4x4',
    selectionMode: 'Replace',
    sprayDensity: 12,
    eyedropperMerged: true,
    tileIndex: 1,
    tileFlipX: false,
    tileFlipY: false,
    tileFlipDiag: false,
  };
}

export class SpriteTabSession {
  public readonly id: string;
  private engine: WasmSpriteEngine;
  public state: EngineState;
  public revision = 0;
  public contentRevision = 0;
  public lastPersistedRevision = 0;
  public dirty = false;
  private disposed = false;
  private listeners = new Set<() => void>();

  private constructor(id: string, engine: WasmSpriteEngine) {
    this.id = id;
    this.engine = engine;
    this.state = JSON.parse(this.engine.get_state_json()) as EngineState;
  }

  static createNew(
    id: string,
    name: string,
    width: number,
    height: number,
    colorMode: ColorModeId = 'rgba',
    presetPalette = 'endesga-32'
  ): SpriteTabSession {
    const engine = new WasmSpriteEngine(name, width, height, colorMode);
    if (presetPalette) {
      engine.load_palette_preset(presetPalette);
    }
    const session = new SpriteTabSession(id, engine);
    session.syncState(false);
    return session;
  }

  static createStarter(id: string, name = 'Arcane Crystal'): SpriteTabSession {
    const engine = new WasmSpriteEngine(name, 32, 32, 'rgba');
    engine.load_palette_preset('endesga-32');
    engine.set_document_name(name);

    const paintDot = (x: number, y: number, hex: string) => {
      const cfg = JSON.stringify({
        tool: 'pencil',
        brushSize: 1,
        brushShape: 'Square',
        pixelPerfect: false,
        ink: 'Simple',
        primary: hex,
        secondary: '#00000000',
        useSecondary: false,
      });
      engine.begin_pointer(x, y, cfg, false);
      engine.end_pointer();
    };

    const drawCrystal = (yShift: number, sparklePhase: number) => {
      // Faceted pixel-art crystal body
      for (let y = 6; y <= 25; y++) {
        const distMid = Math.abs(y - 15.5);
        const halfW = Math.max(1, Math.round(7.5 - distMid * 0.68));
        for (let dx = -halfW; dx <= halfW; dx++) {
          const x = 16 + dx;
          const py = y + yShift;
          const border = Math.abs(dx) === halfW || y === 6 || y === 25;
          if (border) {
            paintDot(x, py, '#1E1B4BFF');
          } else if (dx < 0 && y < 16) {
            paintDot(x, py, '#7DD3FCFF');
          } else if (dx <= 0) {
            paintDot(x, py, '#38BDF8FF');
          } else if (y < 15) {
            paintDot(x, py, '#0284C7FF');
          } else {
            paintDot(x, py, '#1D4ED8FF');
          }
        }
      }
      // Specular highlight pixels
      paintDot(14, 10 + yShift, '#FFFFFFEE');
      paintDot(14, 11 + yShift, '#E0F2FEFF');
      paintDot(15, 10 + yShift, '#BAE6FDFF');

      // Animated sparkles around crystal
      const sx = sparklePhase === 0 ? 8 : 23;
      const sy = sparklePhase === 0 ? 9 : 11;
      paintDot(sx, sy, '#FDE047FF');
      paintDot(sx - 1, sy, '#FEF08AFF');
      paintDot(sx + 1, sy, '#FEF08AFF');
      paintDot(sx, sy - 1, '#FEF08AFF');
      paintDot(sx, sy + 1, '#FEF08AFF');
    };

    drawCrystal(0, 0);
    engine.set_frame_duration(0, 180);

    // Frame 2 (hover bob + opposite sparkle)
    engine.add_frame(180);
    engine.set_active_frame(1);
    drawCrystal(-1, 1);
    engine.set_active_frame(0);
    engine.add_frame_tag('Idle', 0, 1, 'Forward', '#6366F1');

    // Reload via project roundtrip so Undo History starts cleanly at "Open Project"
    const cleanBytes = engine.save_project_bytes();
    engine.free();
    const freshEngine = WasmSpriteEngine.from_project_bytes(cleanBytes);
    return new SpriteTabSession(id, freshEngine);
  }

  static fromFileBytes(id: string, filename: string, bytes: Uint8Array): SpriteTabSession {
    const engine = WasmSpriteEngine.from_file_bytes(filename, bytes);
    return new SpriteTabSession(id, engine);
  }

  static fromProjectBytes(id: string, bytes: Uint8Array): SpriteTabSession {
    const engine = WasmSpriteEngine.from_project_bytes(bytes);
    return new SpriteTabSession(id, engine);
  }

  static fromSpritesheetPng(
    id: string,
    name: string,
    pngBytes: Uint8Array,
    tileW: number,
    tileH: number,
    offsetX: number,
    offsetY: number,
    spacingX: number,
    spacingY: number,
    durationMs: number,
    skipEmpty: boolean
  ): SpriteTabSession {
    const engine = WasmSpriteEngine.from_spritesheet_png(
      name,
      pngBytes,
      tileW,
      tileH,
      offsetX,
      offsetY,
      spacingX,
      spacingY,
      durationMs,
      skipEmpty
    );
    return new SpriteTabSession(id, engine);
  }

  subscribe(listener: () => void): () => void {
    this.listeners.add(listener);
    return () => {
      this.listeners.delete(listener);
    };
  }

  private emit(): void {
    this.revision += 1;
    for (const fn of this.listeners) {
      fn();
    }
  }

  private syncState(markDirty = true): void {
    if (this.disposed) {
      return;
    }
    this.state = JSON.parse(this.engine.get_state_json()) as EngineState;
    if (markDirty) {
      this.contentRevision += 1;
      this.dirty = true;
    }
    this.emit();
  }

  markSaved(): void {
    if (this.disposed) {
      return;
    }
    this.dirty = false;
    this.emit();
  }

  markPersisted(): void {
    this.lastPersistedRevision = this.contentRevision;
  }

  hasUnpersistedChanges(): boolean {
    return !this.disposed && this.contentRevision !== this.lastPersistedRevision;
  }

  renderViewportRgba(includeOverlays = true): Uint8Array {
    return this.engine.render_viewport_rgba(includeOverlays);
  }

  renderFrameRgba(frame: number): Uint8Array {
    return this.engine.render_frame_rgba(frame);
  }

  renderTileRgba(tilesetId: number, tileIndex: number): Uint8Array {
    return this.engine.render_tile_rgba(tilesetId, tileIndex);
  }

  sampleColor(x: number, y: number, merged = true): string {
    return this.engine.sample_color(x, y, merged);
  }

  pointerDown(x: number, y: number, settings: ToolSettings, shiftHeld: boolean): void {
    const configJson = JSON.stringify({
      tool: settings.tool,
      brushSize: settings.brushSize,
      brushShape: settings.brushShape,
      pixelPerfect: settings.pixelPerfect,
      ink: settings.ink,
      primary: settings.primary,
      secondary: settings.secondary,
      useSecondary: settings.useSecondary,
      shadingRamp: settings.shadingRamp,
      tolerance: settings.tolerance,
      contiguous: settings.contiguous,
      eightConnected: settings.eightConnected,
      sampleAllLayers: settings.sampleAllLayers,
      stopAtGrid: settings.stopAtGrid,
      gradientKind: settings.gradientKind,
      dither: settings.dither,
      selectionMode: settings.selectionMode,
      sprayDensity: settings.sprayDensity,
      tileIndex: settings.tileIndex,
      tileFlipX: settings.tileFlipX,
      tileFlipY: settings.tileFlipY,
      tileFlipDiag: settings.tileFlipDiag,
    });
    this.engine.begin_pointer(x, y, configJson, shiftHeld);
    if (settings.tool === 'bucket' || settings.tool === 'magic_wand') {
      this.syncState(true);
    } else {
      this.emit();
    }
  }

  pointerMove(x: number, y: number, shiftHeld: boolean): void {
    this.engine.continue_pointer(x, y, shiftHeld);
    this.emit();
  }

  pointerUp(): void {
    this.engine.end_pointer();
    this.syncState(true);
  }

  setDocumentName(name: string): void {
    this.engine.set_document_name(name);
    this.syncState(true);
  }

  undo(): boolean {
    const ok = this.engine.undo();
    this.syncState(true);
    return ok;
  }

  redo(): boolean {
    const ok = this.engine.redo();
    this.syncState(true);
    return ok;
  }

  jumpHistory(index: number): boolean {
    const ok = this.engine.jump_history(index);
    this.syncState(true);
    return ok;
  }

  selectAll(): void {
    this.engine.select_all();
    this.syncState(false);
  }

  deselect(): void {
    this.engine.deselect();
    this.syncState(true);
  }

  invertSelection(): void {
    this.engine.invert_selection();
    this.syncState(false);
  }

  modifySelection(op: 'expand' | 'contract' | 'border', amount = 1): void {
    this.engine.modify_selection(op, amount);
    this.syncState(false);
  }

  copySelection(merged = false): void {
    this.engine.copy_selection(merged);
    this.syncState(false);
  }

  cutSelection(): void {
    this.engine.cut_selection();
    this.syncState(true);
  }

  pasteClipboard(): void {
    this.engine.paste_clipboard();
    this.syncState(true);
  }

  deleteSelectionPixels(): void {
    this.engine.delete_selection_pixels();
    this.syncState(true);
  }

  updateFloatingTransform(
    x: number,
    y: number,
    scaleX: number,
    scaleY: number,
    angleDeg: number,
    algorithm: 'rotsprite' | 'nearest'
  ): void {
    this.engine.update_floating_transform(x, y, scaleX, scaleY, angleDeg, algorithm);
    this.syncState(false);
  }

  commitFloating(): void {
    this.engine.commit_floating();
    this.syncState(true);
  }

  cancelFloating(): void {
    this.engine.cancel_floating();
    this.contentRevision += 1;
    this.syncState(false);
  }

  captureBrushFromSelection(): void {
    this.engine.capture_brush_from_selection();
    this.syncState(false);
  }

  clearCustomBrush(): void {
    this.engine.clear_custom_brush();
    this.syncState(false);
  }

  // Layers
  setActiveLayer(layerId: number): void {
    this.engine.set_active_layer(layerId);
    this.syncState(false);
  }

  addImageLayer(name: string, parentId?: number | null): number {
    const id = this.engine.add_image_layer(name, parentId ?? null);
    this.syncState(true);
    return id;
  }

  addGroupLayer(name: string, parentId?: number | null): number {
    const id = this.engine.add_group_layer(name, parentId ?? null);
    this.syncState(true);
    return id;
  }

  addTilemapLayer(name: string, tileW = 8, tileH = 8): number {
    const id = this.engine.add_tilemap_layer(name, tileW, tileH);
    this.syncState(true);
    return id;
  }

  captureSelectionToTileset(tilesetId: number): number {
    const idx = this.engine.capture_selection_to_tileset(tilesetId);
    this.syncState(true);
    return idx;
  }

  addReferencePng(name: string, pngBytes: Uint8Array): number {
    const id = this.engine.add_reference_png(name, pngBytes);
    this.syncState(true);
    return id;
  }

  setLayerProps(
    layerId: number,
    patch: {
      name?: string;
      visible?: boolean;
      locked?: boolean;
      continuous?: boolean;
      collapsed?: boolean;
      opacity?: number;
      blendMode?: BlendModeName;
    }
  ): void {
    this.engine.set_layer_props(
      layerId,
      patch.name ?? null,
      patch.visible ?? null,
      patch.locked ?? null,
      patch.continuous ?? null,
      patch.collapsed ?? null,
      patch.opacity ?? null,
      patch.blendMode ?? null
    );
    this.syncState(true);
  }

  duplicateLayer(layerId: number): number {
    const id = this.engine.duplicate_layer(layerId);
    this.syncState(true);
    return id;
  }

  deleteLayer(layerId: number): void {
    this.engine.delete_layer(layerId);
    this.syncState(true);
  }

  moveLayer(layerId: number, newIndex: number): void {
    this.engine.move_layer(layerId, newIndex);
    this.syncState(true);
  }

  mergeLayerDown(layerId: number): number {
    const id = this.engine.merge_layer_down(layerId);
    this.syncState(true);
    return id;
  }

  flattenLayers(): number {
    const id = this.engine.flatten_layers();
    this.syncState(true);
    return id;
  }

  // Frames, Cels, Tags & Slices
  setActiveFrame(frame: number): void {
    this.engine.set_active_frame(frame);
    this.syncState(false);
  }

  addFrame(durationMs = 100): number {
    const idx = this.engine.add_frame(durationMs);
    this.syncState(true);
    return idx;
  }

  duplicateFrame(frame: number): number {
    const idx = this.engine.duplicate_frame(frame);
    this.syncState(true);
    return idx;
  }

  deleteFrame(frame: number): void {
    this.engine.delete_frame(frame);
    this.syncState(true);
  }

  setFrameDuration(frame: number, durationMs: number): void {
    this.engine.set_frame_duration(frame, durationMs);
    this.syncState(true);
  }

  linkCels(layerId: number, frames: number[]): void {
    this.engine.link_cels(layerId, new Uint32Array(frames));
    this.syncState(true);
  }

  unlinkCel(layerId: number, frame: number): void {
    this.engine.unlink_cel(layerId, frame);
    this.syncState(true);
  }

  clearCel(layerId: number, frame: number): void {
    this.engine.clear_cel(layerId, frame);
    this.syncState(true);
  }

  setCelProps(layerId: number, frame: number, opacity?: number, zIndex?: number): void {
    this.engine.set_cel_props(layerId, frame, opacity ?? null, zIndex ?? null);
    this.syncState(true);
  }

  addFrameTag(
    name: string,
    from: number,
    to: number,
    direction: 'Forward' | 'Reverse' | 'PingPong' | 'PingPongReverse',
    colorHex: string
  ): number {
    const id = this.engine.add_frame_tag(name, from, to, direction, colorHex);
    this.syncState(true);
    return id;
  }

  removeFrameTag(tagId: number): void {
    this.engine.remove_frame_tag(tagId);
    this.syncState(true);
  }

  playbackSequence(tagId?: number | null): number[] {
    return Array.from(this.engine.playback_sequence(tagId ?? null));
  }

  removeSlice(sliceId: number): void {
    this.engine.remove_slice(sliceId);
    this.syncState(true);
  }

  updateSlice(slice: SliceState): void {
    const has9 = slice.center !== null;
    const [cx, cy, cw, ch] = slice.center ?? [0, 0, 1, 1];
    const [px, py] = slice.pivot ?? [Math.floor(slice.width / 2), Math.floor(slice.height / 2)];
    this.engine.update_slice(
      slice.id,
      slice.name,
      slice.color,
      slice.x,
      slice.y,
      slice.width,
      slice.height,
      has9,
      cx,
      cy,
      cw,
      ch,
      px,
      py
    );
    this.syncState(true);
  }

  // Symmetry, Tiled, Grid, Onion Skin & Palette
  setSymmetry(
    horizontal: boolean,
    vertical: boolean,
    diagonal: boolean,
    xAxis: number,
    yAxis: number
  ): void {
    this.engine.set_symmetry(horizontal, vertical, diagonal, xAxis, yAxis);
    this.syncState(true);
  }

  setTiledMode(mode: TiledModeId): void {
    this.engine.set_tiled_mode(mode);
    this.syncState(true);
  }

  setGrid(grid: EngineState['grid']): void {
    this.engine.set_grid(
      grid.pixelGridVisible,
      grid.tileGridVisible,
      grid.snapToGrid,
      grid.gridWidth,
      grid.gridHeight,
      grid.offsetX,
      grid.offsetY
    );
    this.syncState(true);
  }

  setOnionSkin(
    enabled: boolean,
    prevFrames: number,
    nextFrames: number,
    opacity: number,
    redBlueTint: boolean,
    inFront: boolean
  ): void {
    this.engine.set_onion_skin(enabled, prevFrames, nextFrames, opacity, redBlueTint, inFront);
    this.syncState(true);
  }

  loadPalettePreset(presetId: string): void {
    this.engine.load_palette_preset(presetId);
    this.syncState(true);
  }

  setPaletteColor(index: number, hex: string): void {
    this.engine.set_palette_color(index, hex);
    this.syncState(true);
  }

  addPaletteColor(hex: string): number {
    const idx = this.engine.add_palette_color(hex);
    this.syncState(true);
    return idx;
  }

  removePaletteColor(index: number): void {
    this.engine.remove_palette_color(index);
    this.syncState(true);
  }

  sortPalette(by: 'luminance' | 'hue' | 'saturation'): void {
    this.engine.sort_palette(by);
    this.syncState(true);
  }

  paletteRamp(fromIdx: number, toIdx: number): void {
    this.engine.palette_ramp(fromIdx, toIdx);
    this.syncState(true);
  }

  quantizePaletteFromSprite(maxColors = 32): void {
    this.engine.quantize_palette_from_sprite(maxColors);
    this.syncState(true);
  }

  exportPaletteText(format: 'gpl' | 'pal' | 'hex'): string {
    return this.engine.export_palette_text(format);
  }

  importPaletteText(text: string, format: 'gpl' | 'pal' | 'hex'): void {
    this.engine.import_palette_text(text, format);
    this.syncState(true);
  }

  // FX & Sprite Geometry
  previewFxRgba(
    fx: FxRequest,
    scope: 'cel' | 'frame' | 'all_frames' | 'sprite' = 'cel'
  ): Uint8Array {
    return this.engine.preview_fx_rgba(JSON.stringify(fx), scope);
  }

  applyFx(
    fx: FxRequest,
    scope: 'cel' | 'frame' | 'all_frames' | 'sprite' = 'cel'
  ): void {
    this.engine.apply_fx(JSON.stringify(fx), scope);
    this.syncState(true);
  }

  flip(horizontal: boolean, scope: 'cel' | 'sprite' = 'sprite'): void {
    this.engine.flip(horizontal, scope);
    this.syncState(true);
  }

  rotate90(clockwise: boolean, scope: 'cel' | 'sprite' = 'sprite'): void {
    this.engine.rotate_90(clockwise, scope);
    this.syncState(true);
  }

  resizeCanvas(width: number, height: number, offsetX: number, offsetY: number): void {
    this.engine.resize_canvas(width, height, offsetX, offsetY);
    this.syncState(true);
  }

  resizeSprite(width: number, height: number): void {
    this.engine.resize_sprite(width, height);
    this.syncState(true);
  }

  trimSprite(): void {
    this.engine.trim_sprite();
    this.syncState(true);
  }

  setColorMode(mode: ColorModeId): void {
    this.engine.set_color_mode(mode);
    this.syncState(true);
  }

  // Binary Persistence & Exporters
  saveProjectBytes(): Uint8Array {
    return this.engine.save_project_bytes();
  }

  exportAseprite(): Uint8Array {
    return this.engine.export_aseprite();
  }

  exportPng(frame = this.state.activeFrame, scale = 1): Uint8Array {
    return this.engine.export_png(frame, scale);
  }

  exportGif(scale = 1, repeatInfinite = true, tagId?: number | null): Uint8Array {
    return this.engine.export_gif(scale, repeatInfinite, tagId ?? null);
  }

  exportSvg(frame = this.state.activeFrame, scale = 1): string {
    return this.engine.export_svg(frame, scale);
  }

  exportSpritesheet(opts: SpritesheetExportRequest): SpritesheetExportResult {
    const out = this.engine.export_spritesheet(JSON.stringify(opts));
    try {
      return {
        pngBytes: out.png_bytes(),
        metadataJson: out.metadata_json(),
        width: out.width(),
        height: out.height(),
      };
    } finally {
      out.free();
    }
  }

  generateThumbnailDataUrl(): string {
    const pngBytes = this.exportPng(0, 1);
    let binary = '';
    for (let i = 0; i < pngBytes.length; i++) {
      binary += String.fromCharCode(pngBytes[i]);
    }
    const b64 =
      typeof btoa === 'function' ? btoa(binary) : Buffer.from(pngBytes).toString('base64');
    return `data:image/png;base64,${b64}`;
  }

  dispose(): void {
    if (this.disposed) {
      return;
    }
    this.disposed = true;
    this.listeners.clear();
    this.engine.free();
  }
}
