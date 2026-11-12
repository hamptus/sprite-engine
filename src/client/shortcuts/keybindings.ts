export type CommandCategory =
  | 'File'
  | 'Edit'
  | 'Tool'
  | 'Select'
  | 'Sprite'
  | 'Layer'
  | 'Frame'
  | 'FX'
  | 'View';

export interface CommandDefinition {
  id: string;
  title: string;
  category: CommandCategory;
  shortcutLabel?: string;
  keywords: string[];
}

export interface KeyEventLike {
  key: string;
  ctrlKey: boolean;
  metaKey: boolean;
  shiftKey: boolean;
  altKey: boolean;
}

export const COMMAND_REGISTRY: readonly CommandDefinition[] = [
  // File
  {
    id: 'file.new',
    title: 'New Sprite...',
    category: 'File',
    shortcutLabel: 'Alt+Shift+N',
    keywords: ['create', 'canvas', 'document', 'blank'],
  },
  {
    id: 'file.open',
    title: 'Open File (.aseprite, .png, .gif, .spritestudio)...',
    category: 'File',
    shortcutLabel: 'Cmd/Ctrl+O',
    keywords: ['import', 'load', 'ase', 'aseprite', 'png', 'gif'],
  },
  {
    id: 'file.importSpritesheet',
    title: 'Import Sprite Sheet Grid...',
    category: 'File',
    keywords: ['atlas', 'slice', 'tiles', 'strip', 'import'],
  },
  {
    id: 'file.exportCenter',
    title: 'Export Sprite / Sheet / GIF...',
    category: 'File',
    shortcutLabel: 'Cmd/Ctrl+Shift+E',
    keywords: ['save', 'download', 'png', 'gif', 'svg', 'atlas', 'json'],
  },
  {
    id: 'file.exportAseprite',
    title: 'Quick Download .aseprite Binary',
    category: 'File',
    shortcutLabel: 'Cmd/Ctrl+S',
    keywords: ['aseprite', 'ase', 'binary', 'save', 'native'],
  },

  // Edit
  {
    id: 'edit.undo',
    title: 'Undo',
    category: 'Edit',
    shortcutLabel: 'Cmd/Ctrl+Z',
    keywords: ['history', 'revert', 'back'],
  },
  {
    id: 'edit.redo',
    title: 'Redo',
    category: 'Edit',
    shortcutLabel: 'Cmd/Ctrl+Shift+Z',
    keywords: ['history', 'forward'],
  },
  {
    id: 'edit.cut',
    title: 'Cut Selection',
    category: 'Edit',
    shortcutLabel: 'Cmd/Ctrl+X',
    keywords: ['clipboard', 'remove'],
  },
  {
    id: 'edit.copy',
    title: 'Copy Selection',
    category: 'Edit',
    shortcutLabel: 'Cmd/Ctrl+C',
    keywords: ['clipboard', 'duplicate'],
  },
  {
    id: 'edit.copyMerged',
    title: 'Copy Merged Selection',
    category: 'Edit',
    shortcutLabel: 'Cmd/Ctrl+Shift+C',
    keywords: ['clipboard', 'composite', 'visible'],
  },
  {
    id: 'edit.paste',
    title: 'Paste Floating Selection',
    category: 'Edit',
    shortcutLabel: 'Cmd/Ctrl+V',
    keywords: ['clipboard', 'floating', 'rotsprite'],
  },
  {
    id: 'edit.deletePixels',
    title: 'Clear Selected Pixels',
    category: 'Edit',
    shortcutLabel: 'Delete',
    keywords: ['erase', 'clear', 'backspace'],
  },
  {
    id: 'edit.captureBrush',
    title: 'New Custom Brush from Selection',
    category: 'Edit',
    shortcutLabel: 'Cmd/Ctrl+B',
    keywords: ['stamp', 'custom brush', 'pattern'],
  },

  // Tools (Aseprite muscle memory)
  {
    id: 'tool.pencil',
    title: 'Pencil Tool',
    category: 'Tool',
    shortcutLabel: 'B',
    keywords: ['draw', 'brush', 'pixel-perfect'],
  },
  {
    id: 'tool.spray',
    title: 'Spray Brush Tool',
    category: 'Tool',
    shortcutLabel: 'Shift+B',
    keywords: ['airbrush', 'scatter', 'particles'],
  },
  {
    id: 'tool.eraser',
    title: 'Eraser Tool',
    category: 'Tool',
    shortcutLabel: 'E',
    keywords: ['clear', 'transparent', 'remove'],
  },
  {
    id: 'tool.colorReplacer',
    title: 'Color Replacer Tool',
    category: 'Tool',
    shortcutLabel: 'Shift+E',
    keywords: ['swap', 'recolor', 'replace'],
  },
  {
    id: 'tool.shading',
    title: 'Shading Ink Tool',
    category: 'Tool',
    shortcutLabel: 'S',
    keywords: ['ramp', 'light', 'shadow', 'aseprite shading'],
  },
  {
    id: 'tool.eyedropper',
    title: 'Eyedropper Tool',
    category: 'Tool',
    shortcutLabel: 'I',
    keywords: ['pick', 'color', 'sample', 'pipette'],
  },
  {
    id: 'tool.bucket',
    title: 'Paint Bucket (Flood Fill)',
    category: 'Tool',
    shortcutLabel: 'G',
    keywords: ['fill', 'contiguous', 'tolerance'],
  },
  {
    id: 'tool.gradient',
    title: 'Gradient & Bayer Dithering Tool',
    category: 'Tool',
    shortcutLabel: 'Shift+G',
    keywords: ['dither', 'bayer', 'linear', 'radial'],
  },
  {
    id: 'tool.line',
    title: 'Line Tool (Shift = Snap / Isometric)',
    category: 'Tool',
    shortcutLabel: 'L',
    keywords: ['segment', 'isometric', 'bresenham'],
  },
  {
    id: 'tool.curve',
    title: 'Bezier Curve Tool',
    category: 'Tool',
    shortcutLabel: 'Shift+L',
    keywords: ['arc', 'spline', 'bezier'],
  },
  {
    id: 'tool.rect',
    title: 'Rectangle Tool',
    category: 'Tool',
    shortcutLabel: 'U',
    keywords: ['box', 'square', 'border'],
  },
  {
    id: 'tool.filledRect',
    title: 'Filled Rectangle Tool',
    category: 'Tool',
    shortcutLabel: 'Shift+U',
    keywords: ['box', 'solid', 'square'],
  },
  {
    id: 'tool.ellipse',
    title: 'Ellipse Tool',
    category: 'Tool',
    shortcutLabel: 'C',
    keywords: ['circle', 'oval'],
  },
  {
    id: 'tool.filledEllipse',
    title: 'Filled Ellipse Tool',
    category: 'Tool',
    shortcutLabel: 'Shift+C',
    keywords: ['circle', 'oval', 'solid'],
  },
  {
    id: 'tool.contour',
    title: 'Contour Filled Polygon Tool',
    category: 'Tool',
    shortcutLabel: 'D',
    keywords: ['lasso fill', 'freeform', 'polygon'],
  },
  {
    id: 'tool.jumble',
    title: 'Jumble / Blur Pixel Tool',
    category: 'Tool',
    shortcutLabel: 'R',
    keywords: ['scramble', 'soften', 'mix'],
  },
  {
    id: 'tool.selectRect',
    title: 'Rectangular Marquee Selection',
    category: 'Tool',
    shortcutLabel: 'M',
    keywords: ['marquee', 'box select'],
  },
  {
    id: 'tool.selectEllipse',
    title: 'Elliptical Marquee Selection',
    category: 'Tool',
    shortcutLabel: 'Shift+M',
    keywords: ['circle select', 'marquee'],
  },
  {
    id: 'tool.selectLasso',
    title: 'Freehand Lasso Selection',
    category: 'Tool',
    shortcutLabel: 'Q',
    keywords: ['freeform', 'polygon select'],
  },
  {
    id: 'tool.magicWand',
    title: 'Magic Wand Selection',
    category: 'Tool',
    shortcutLabel: 'W',
    keywords: ['color select', 'contiguous'],
  },
  {
    id: 'tool.move',
    title: 'Move / Transform Tool',
    category: 'Tool',
    shortcutLabel: 'V',
    keywords: ['translate', 'cel', 'floating'],
  },
  {
    id: 'tool.slice',
    title: '9-Slice Region Tool',
    category: 'Tool',
    shortcutLabel: 'Shift+S',
    keywords: ['9-patch', 'ui', 'pivot', 'bounds'],
  },
  {
    id: 'tool.tilePaint',
    title: 'Tilemap Brush Tool',
    category: 'Tool',
    shortcutLabel: 'T',
    keywords: ['tileset', 'grid', 'level'],
  },
  {
    id: 'tool.hand',
    title: 'Hand Pan Tool',
    category: 'Tool',
    shortcutLabel: 'H',
    keywords: ['scroll', 'pan', 'viewport'],
  },
  {
    id: 'tool.swapColors',
    title: 'Swap Primary & Secondary Colors',
    category: 'Tool',
    shortcutLabel: 'X',
    keywords: ['foreground', 'background', 'switch'],
  },
  {
    id: 'tool.brushSmaller',
    title: 'Decrease Brush Size',
    category: 'Tool',
    shortcutLabel: '[',
    keywords: ['radius', 'smaller'],
  },
  {
    id: 'tool.brushLarger',
    title: 'Increase Brush Size',
    category: 'Tool',
    shortcutLabel: ']',
    keywords: ['radius', 'bigger'],
  },

  // Select
  {
    id: 'select.all',
    title: 'Select All',
    category: 'Select',
    shortcutLabel: 'Cmd/Ctrl+A',
    keywords: ['canvas', 'everything'],
  },
  {
    id: 'select.deselect',
    title: 'Deselect',
    category: 'Select',
    shortcutLabel: 'Cmd/Ctrl+D',
    keywords: ['clear selection', 'none'],
  },
  {
    id: 'select.invert',
    title: 'Invert Selection',
    category: 'Select',
    shortcutLabel: 'Cmd/Ctrl+Shift+I',
    keywords: ['opposite', 'mask'],
  },

  // Sprite
  {
    id: 'sprite.resize',
    title: 'Resize Sprite / Canvas Size...',
    category: 'Sprite',
    keywords: ['dimensions', 'scale', 'crop', 'anchor'],
  },
  {
    id: 'sprite.trim',
    title: 'Trim Transparent Borders',
    category: 'Sprite',
    keywords: ['autocrop', 'bounds', 'tight'],
  },
  {
    id: 'sprite.flipH',
    title: 'Flip Horizontal',
    category: 'Sprite',
    shortcutLabel: 'Shift+H',
    keywords: ['mirror', 'horizontal'],
  },
  {
    id: 'sprite.flipV',
    title: 'Flip Vertical',
    category: 'Sprite',
    shortcutLabel: 'Shift+V',
    keywords: ['mirror', 'vertical'],
  },
  {
    id: 'sprite.rotate90CW',
    title: 'Rotate 90° Clockwise',
    category: 'Sprite',
    keywords: ['turn', 'spin'],
  },

  // Layer & Frame
  {
    id: 'layer.newImage',
    title: 'New Image Layer',
    category: 'Layer',
    shortcutLabel: 'Shift+N',
    keywords: ['add layer'],
  },
  {
    id: 'layer.newTilemap',
    title: 'New Tilemap Layer',
    category: 'Layer',
    keywords: ['tileset', 'grid'],
  },
  {
    id: 'frame.new',
    title: 'New Frame',
    category: 'Frame',
    shortcutLabel: 'Alt+N',
    keywords: ['animation', 'timeline', 'cel'],
  },
  {
    id: 'frame.prev',
    title: 'Previous Frame',
    category: 'Frame',
    shortcutLabel: ',',
    keywords: ['step back', 'left'],
  },
  {
    id: 'frame.next',
    title: 'Next Frame',
    category: 'Frame',
    shortcutLabel: '.',
    keywords: ['step forward', 'right'],
  },
  {
    id: 'frame.playToggle',
    title: 'Play / Pause Animation',
    category: 'Frame',
    shortcutLabel: 'Enter',
    keywords: ['preview', 'loop', 'timeline'],
  },
  {
    id: 'frame.onionSkin',
    title: 'Toggle Onion Skinning',
    category: 'Frame',
    shortcutLabel: 'F',
    keywords: ['ghost', 'red blue', 'animation'],
  },

  // FX
  {
    id: 'fx.outline',
    title: 'Pixel Outline FX...',
    category: 'FX',
    shortcutLabel: 'Shift+O',
    keywords: ['border', 'stroke', 'silhouette', 'aseprite outline'],
  },
  {
    id: 'fx.adjustments',
    title: 'Color Adjustments & Convolution FX...',
    category: 'FX',
    shortcutLabel: 'Cmd/Ctrl+U',
    keywords: ['hsv', 'brightness', 'contrast', 'curves', 'invert', 'replace color', 'despeckle'],
  },

  // View
  {
    id: 'view.zoomIn',
    title: 'Zoom In',
    category: 'View',
    shortcutLabel: '+',
    keywords: ['magnify', 'scale'],
  },
  {
    id: 'view.zoomOut',
    title: 'Zoom Out',
    category: 'View',
    shortcutLabel: '-',
    keywords: ['shrink', 'scale'],
  },
  {
    id: 'view.zoomFit',
    title: 'Fit Canvas in Viewport',
    category: 'View',
    shortcutLabel: '0',
    keywords: ['center', 'reset zoom'],
  },
  {
    id: 'view.pixelGrid',
    title: 'Toggle Pixel Grid',
    category: 'View',
    shortcutLabel: "Cmd/Ctrl+'",
    keywords: ['grid', 'lines'],
  },
  {
    id: 'view.tiledMode',
    title: 'Cycle Tiled Mode (None / Both / X / Y)',
    category: 'View',
    keywords: ['seamless', 'wrap', 'pattern'],
  },
  {
    id: 'view.zenMode',
    title: 'Toggle Zen Focus Mode (Hide Docks)',
    category: 'View',
    shortcutLabel: 'Tab',
    keywords: ['fullscreen', 'minimal', 'chrome'],
  },
  {
    id: 'view.commandPalette',
    title: 'Open Command Palette',
    category: 'View',
    shortcutLabel: 'Cmd/Ctrl+K',
    keywords: ['search', 'actions'],
  },
  {
    id: 'view.shortcuts',
    title: 'Keyboard Shortcuts Reference',
    category: 'View',
    shortcutLabel: '?',
    keywords: ['help', 'hotkeys', 'cheat sheet'],
  },
] as const;

export function filterCommands(query: string): CommandDefinition[] {
  const clean = query.trim().toLowerCase();
  if (!clean) {
    return [...COMMAND_REGISTRY];
  }
  const tokens = clean.split(/\s+/);
  return COMMAND_REGISTRY.filter((cmd) => {
    const haystack = [cmd.title, cmd.category, cmd.id, cmd.shortcutLabel ?? '', ...cmd.keywords]
      .join(' ')
      .toLowerCase();
    return tokens.every((tok) => haystack.includes(tok));
  });
}

export function matchShortcut(e: KeyEventLike): string | null {
  const mod = e.metaKey || e.ctrlKey;
  const lower = e.key.length === 1 ? e.key.toLowerCase() : e.key;

  if (mod) {
    if (lower === 'k') return 'view.commandPalette';
    if (lower === 'z' && e.shiftKey) return 'edit.redo';
    if (lower === 'y' && !e.shiftKey) return 'edit.redo';
    if (lower === 'z' && !e.shiftKey) return 'edit.undo';
    if (lower === 's' && !e.shiftKey) return 'file.exportAseprite';
    if (lower === 'e' && e.shiftKey) return 'file.exportCenter';
    if (lower === 'o' && !e.shiftKey) return 'file.open';
    if (lower === 'a' && !e.shiftKey) return 'select.all';
    if (lower === 'd' && !e.shiftKey) return 'select.deselect';
    if (lower === 'i' && e.shiftKey) return 'select.invert';
    if (lower === 'x' && !e.shiftKey) return 'edit.cut';
    if (lower === 'c' && e.shiftKey) return 'edit.copyMerged';
    if (lower === 'c' && !e.shiftKey) return 'edit.copy';
    if (lower === 'v' && !e.shiftKey) return 'edit.paste';
    if (lower === 'b' && !e.shiftKey) return 'edit.captureBrush';
    if (lower === 'u' && !e.shiftKey) return 'fx.adjustments';
    if (lower === "'") return 'view.pixelGrid';
    return null;
  }

  if (e.altKey) {
    if (lower === 'n' && e.shiftKey) return 'file.new';
    if (lower === 'n' && !e.shiftKey) return 'frame.new';
    return null;
  }

  if (e.key === 'Tab') return 'view.zenMode';
  if (e.key === 'Enter') return 'frame.playToggle';
  if (e.key === 'Delete' || e.key === 'Backspace') return 'edit.deletePixels';
  if (e.key === '?') return 'view.shortcuts';

  if (e.shiftKey) {
    switch (lower) {
      case 'o':
        return 'fx.outline';
      case 'b':
        return 'tool.spray';
      case 'e':
        return 'tool.colorReplacer';
      case 'g':
        return 'tool.gradient';
      case 'l':
        return 'tool.curve';
      case 'u':
        return 'tool.filledRect';
      case 'c':
        return 'tool.filledEllipse';
      case 'm':
        return 'tool.selectEllipse';
      case 's':
        return 'tool.slice';
      case 'h':
        return 'sprite.flipH';
      case 'v':
        return 'sprite.flipV';
      case 'n':
        return 'layer.newImage';
      default:
        break;
    }
  }

  switch (lower) {
    case 'b':
      return 'tool.pencil';
    case 'e':
      return 'tool.eraser';
    case 's':
      return 'tool.shading';
    case 'i':
      return 'tool.eyedropper';
    case 'g':
      return 'tool.bucket';
    case 'l':
      return 'tool.line';
    case 'u':
      return 'tool.rect';
    case 'c':
      return 'tool.ellipse';
    case 'd':
      return 'tool.contour';
    case 'r':
      return 'tool.jumble';
    case 'm':
      return 'tool.selectRect';
    case 'q':
      return 'tool.selectLasso';
    case 'w':
      return 'tool.magicWand';
    case 'v':
      return 'tool.move';
    case 't':
      return 'tool.tilePaint';
    case 'h':
      return 'tool.hand';
    case 'x':
      return 'tool.swapColors';
    case '[':
      return 'tool.brushSmaller';
    case ']':
      return 'tool.brushLarger';
    case ',':
      return 'frame.prev';
    case '.':
      return 'frame.next';
    case 'f':
      return 'frame.onionSkin';
    case '=':
    case '+':
      return 'view.zoomIn';
    case '-':
      return 'view.zoomOut';
    case '0':
      return 'view.zoomFit';
    default:
      return null;
  }
}
