import React from 'react';
import {
  ArrowLeftRight,
  Blend,
  BoxSelect,
  Circle,
  Crop,
  Droplets,
  Eraser,
  Grid,
  Hand,
  Lasso,
  Minus,
  Move,
  PaintBucket,
  Pencil,
  Pentagon,
  Pipette,
  RefreshCw,
  Shuffle,
  Sparkles,
  Spline,
  Square,
  SunMedium,
  Wand2,
} from 'lucide-react';
import type { ToolId } from '../wasm/engineClient';
import { hexToCssRgba } from '../utils/colorUtils';

interface ToolButtonDef {
  id: ToolId;
  label: string;
  shortcut: string;
  icon: React.ComponentType<{ className?: string }>;
  filledBadge?: boolean;
}

const TOOL_GROUPS: ToolButtonDef[][] = [
  [
    { id: 'pencil', label: 'Pencil', shortcut: 'B', icon: Pencil },
    { id: 'shading', label: 'Shading Ink', shortcut: 'S', icon: SunMedium },
    { id: 'spray', label: 'Spray Brush', shortcut: 'Shift+B', icon: Sparkles },
    { id: 'eraser', label: 'Eraser', shortcut: 'E', icon: Eraser },
    { id: 'color_replacer', label: 'Color Replacer', shortcut: 'Shift+E', icon: RefreshCw },
    { id: 'jumble', label: 'Jumble Pixels', shortcut: 'R', icon: Shuffle },
    { id: 'blur', label: 'Blur / Soften', shortcut: '', icon: Droplets },
  ],
  [
    { id: 'bucket', label: 'Paint Bucket', shortcut: 'G', icon: PaintBucket },
    { id: 'gradient', label: 'Gradient & Bayer Dither', shortcut: 'Shift+G', icon: Blend },
    { id: 'eyedropper', label: 'Eyedropper', shortcut: 'I', icon: Pipette },
  ],
  [
    { id: 'line', label: 'Line (Shift = Snap/Iso)', shortcut: 'L', icon: Minus },
    { id: 'curve', label: 'Bezier Curve', shortcut: 'Shift+L', icon: Spline },
    { id: 'rect', label: 'Rectangle', shortcut: 'U', icon: Square },
    {
      id: 'filled_rect',
      label: 'Filled Rectangle',
      shortcut: 'Shift+U',
      icon: Square,
      filledBadge: true,
    },
    { id: 'ellipse', label: 'Ellipse', shortcut: 'C', icon: Circle },
    {
      id: 'filled_ellipse',
      label: 'Filled Ellipse',
      shortcut: 'Shift+C',
      icon: Circle,
      filledBadge: true,
    },
    { id: 'contour', label: 'Contour Polygon Fill', shortcut: 'D', icon: Pentagon },
  ],
  [
    { id: 'select_rect', label: 'Rect Marquee', shortcut: 'M', icon: BoxSelect },
    { id: 'select_ellipse', label: 'Ellipse Marquee', shortcut: 'Shift+M', icon: Circle },
    { id: 'select_lasso', label: 'Freehand Lasso', shortcut: 'Q', icon: Lasso },
    { id: 'magic_wand', label: 'Magic Wand', shortcut: 'W', icon: Wand2 },
    { id: 'move', label: 'Move Cel / Floating Selection', shortcut: 'V', icon: Move },
  ],
  [
    { id: 'tile_paint', label: 'Tilemap Brush', shortcut: 'T', icon: Grid },
    { id: 'slice', label: '9-Slice Region Tool', shortcut: 'Shift+S', icon: Crop },
    { id: 'hand', label: 'Hand Pan', shortcut: 'H', icon: Hand },
  ],
];

interface ToolRailProps {
  activeTool: ToolId;
  primaryColor: string;
  secondaryColor: string;
  onSelectTool: (tool: ToolId) => void;
  onSwapColors: () => void;
}

export const ToolRail: React.FC<ToolRailProps> = ({
  activeTool,
  primaryColor,
  secondaryColor,
  onSelectTool,
  onSwapColors,
}) => {
  return (
    <aside className="w-12 bg-zinc-950 border-r border-zinc-800/90 flex flex-col items-center py-2 gap-1.5 overflow-y-auto shrink-0 z-20">
      {TOOL_GROUPS.map((group, gIdx) => (
        <React.Fragment key={gIdx}>
          <div className="flex flex-col items-center gap-0.5 w-full px-1.5">
            {group.map((tool) => {
              const Icon = tool.icon;
              const active = activeTool === tool.id;
              return (
                <button
                  key={tool.id}
                  type="button"
                  data-testid={`tool-${tool.id}`}
                  aria-label={tool.label}
                  title={
                    tool.shortcut ? `${tool.label} (${tool.shortcut})` : tool.label
                  }
                  onClick={() => onSelectTool(tool.id)}
                  className={`relative w-8 h-8 rounded-md flex items-center justify-center transition-colors ${
                    active
                      ? 'bg-indigo-600 text-white shadow-xs'
                      : 'text-zinc-400 hover:bg-zinc-800/90 hover:text-zinc-100'
                  }`}
                >
                  <Icon className="w-4 h-4" />
                  {tool.filledBadge && (
                    <span className="absolute bottom-1 right-1 w-1.5 h-1.5 rounded-xs bg-current" />
                  )}
                </button>
              );
            })}
          </div>
          {gIdx < TOOL_GROUPS.length - 1 && (
            <div className="w-6 border-t border-zinc-800/80 my-0.5" />
          )}
        </React.Fragment>
      ))}

      <div className="mt-auto pt-2 flex flex-col items-center gap-1">
        <div className="relative w-8 h-8" title="Primary / Secondary Colors (X to swap)">
          <div
            className="absolute bottom-0 right-0 w-5 h-5 rounded border border-zinc-600 checkerboard-dark overflow-hidden"
            onClick={onSwapColors}
          >
            <div
              className="w-full h-full"
              style={{ backgroundColor: hexToCssRgba(secondaryColor) }}
            />
          </div>
          <div
            className="absolute top-0 left-0 w-5 h-5 rounded border border-white/80 shadow-sm checkerboard-dark overflow-hidden"
            onClick={onSwapColors}
          >
            <div
              className="w-full h-full"
              style={{ backgroundColor: hexToCssRgba(primaryColor) }}
            />
          </div>
        </div>
        <button
          type="button"
          data-testid="rail-swap-colors"
          onClick={onSwapColors}
          title="Swap Colors (X)"
          className="p-1 rounded text-zinc-400 hover:text-zinc-100 hover:bg-zinc-800"
        >
          <ArrowLeftRight className="w-3 h-3" />
        </button>
      </div>
    </aside>
  );
};
