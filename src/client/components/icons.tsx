import type { Child, FC } from 'hono/jsx/dom';

export interface IconProps {
  className?: string;
}

const SvgBase: FC<{ className?: string; children: Child }> = ({ className = 'w-4 h-4', children }) => (
  <svg
    xmlns="http://www.w3.org/2000/svg"
    viewBox="0 0 24 24"
    fill="none"
    stroke="currentColor"
    stroke-width="2"
    stroke-linecap="round"
    stroke-linejoin="round"
    className={className}
    aria-hidden="true"
  >
    {children}
  </svg>
);

export const Sparkles: FC<IconProps> = ({ className }) => (
  <SvgBase className={className}>
    <path d="M12 3l1.9 5.8L20 10.8l-6.1 1.9L12 18.5l-1.9-5.8L4 10.8l6.1-2L12 3z" />
    <path d="M5 3v4M3 5h4M19 17v4M17 19h4" />
  </SvgBase>
);

export const Plus: FC<IconProps> = ({ className }) => (
  <SvgBase className={className}>
    <path d="M12 5v14M5 12h14" />
  </SvgBase>
);

export const Minus: FC<IconProps> = ({ className }) => (
  <SvgBase className={className}>
    <path d="M5 12h14" />
  </SvgBase>
);

export const X: FC<IconProps> = ({ className }) => (
  <SvgBase className={className}>
    <path d="M18 6L6 18M6 6l12 12" />
  </SvgBase>
);

export const Check: FC<IconProps> = ({ className }) => (
  <SvgBase className={className}>
    <path d="M20 6L9 17l-5-5" />
  </SvgBase>
);

export const Command: FC<IconProps> = ({ className }) => (
  <SvgBase className={className}>
    <path d="M18 3a3 3 0 0 0-3 3v12a3 3 0 0 0 3 3 3 3 0 0 0 3-3 3 3 0 0 0-3-3H6a3 3 0 0 0-3 3 3 3 0 0 0 3 3 3 3 0 0 0 3-3V6a3 3 0 0 0-3-3 3 3 0 0 0-3 3 3 3 0 0 0 3 3h12a3 3 0 0 0 3-3 3 3 0 0 0-3-3z" />
  </SvgBase>
);

export const Download: FC<IconProps> = ({ className }) => (
  <SvgBase className={className}>
    <path d="M21 15v4a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2v-4M7 10l5 5 5-5M12 15V3" />
  </SvgBase>
);

export const Upload: FC<IconProps> = ({ className }) => (
  <SvgBase className={className}>
    <path d="M21 15v4a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2v-4M17 8l-5-5-5 5M12 3v12" />
  </SvgBase>
);

export const HelpCircle: FC<IconProps> = ({ className }) => (
  <SvgBase className={className}>
    <circle cx="12" cy="12" r="10" />
    <path d="M9.1 9a3 3 0 0 1 5.8 1c0 2-3 3-3 3M12 17h.01" />
  </SvgBase>
);

export const Wifi: FC<IconProps> = ({ className }) => (
  <SvgBase className={className}>
    <path d="M5 12.55a11 11 0 0 1 14.08 0M1.42 9a16 16 0 0 1 21.16 0M8.53 16.11a6 6 0 0 1 6.95 0M12 20h.01" />
  </SvgBase>
);

export const WifiOff: FC<IconProps> = ({ className }) => (
  <SvgBase className={className}>
    <path d="M1 1l22 22M16.72 11.06A10.94 10.94 0 0 1 19 12.55M5 12.55a10.94 10.94 0 0 1 5.17-2.39M10.71 5.05A16 16 0 0 1 22.58 9M1.42 9a15.91 15.91 0 0 1 4.7-2.88M8.53 16.11a6 6 0 0 1 6.95 0M12 20h.01" />
  </SvgBase>
);

export const Pencil: FC<IconProps> = ({ className }) => (
  <SvgBase className={className}>
    <path d="M17 3a2.85 2.83 0 1 1 4 4L7.5 20.5 2 22l1.5-5.5Z" />
  </SvgBase>
);

export const SunMedium: FC<IconProps> = ({ className }) => (
  <SvgBase className={className}>
    <circle cx="12" cy="12" r="4" />
    <path d="M12 3v2M12 19v2M3 12h2M19 12h2M5.6 5.6l1.4 1.4M17 17l1.4 1.4M18.4 5.6L17 7M7 17l-1.4 1.4" />
  </SvgBase>
);

export const Eraser: FC<IconProps> = ({ className }) => (
  <SvgBase className={className}>
    <path d="m7 21-4.3-4.3c-1-1-1-2.5 0-3.4l9.6-9.6c1-1 2.5-1 3.4 0l5.6 5.6c1 1 1 2.5 0 3.4L13 21M22 21H7M5 11l9 9" />
  </SvgBase>
);

export const RefreshCw: FC<IconProps> = ({ className }) => (
  <SvgBase className={className}>
    <path d="M3 12a9 9 0 0 1 15-6.7L21 8M21 3v5h-5M21 12a9 9 0 0 1-15 6.7L3 16M3 21v-5h5" />
  </SvgBase>
);

export const Shuffle: FC<IconProps> = ({ className }) => (
  <SvgBase className={className}>
    <path d="M16 3h5v5M4 20L21 3M21 16v5h-5M15 15l6 6M4 4l5 5" />
  </SvgBase>
);

export const Droplets: FC<IconProps> = ({ className }) => (
  <SvgBase className={className}>
    <path d="M7 16.3c2.2 0 4-1.8 4-4 0-3.3-4-6.3-4-6.3S3 9 3 12.3c0 2.2 1.8 4 4 4zM17 19c1.7 0 3-1.3 3-3 0-2.5-3-5-3-5s-3 2.5-3 5c0 1.7 1.3 3 3 3z" />
  </SvgBase>
);

export const PaintBucket: FC<IconProps> = ({ className }) => (
  <SvgBase className={className}>
    <path d="m19 11-8-8-8.6 8.6a2 2 0 0 0 0 2.8l5.2 5.2c.8.8 2 .8 2.8 0L19 11zM5 2l5 5M2 13h15M20 15s-2 2.2-2 3.5a2 2 0 0 0 4 0c0-1.3-2-3.5-2-3.5z" />
  </SvgBase>
);

export const Blend: FC<IconProps> = ({ className }) => (
  <SvgBase className={className}>
    <circle cx="9" cy="9" r="6" />
    <circle cx="15" cy="15" r="6" />
  </SvgBase>
);

export const Pipette: FC<IconProps> = ({ className }) => (
  <SvgBase className={className}>
    <path d="m2 22 1-1h3l9-9M3 21v-3l9-9M15 6l3.4-3.4a2.1 2.1 0 1 1 3 3L18 9l-3-3zM14 5l5 5" />
  </SvgBase>
);

export const Spline: FC<IconProps> = ({ className }) => (
  <SvgBase className={className}>
    <circle cx="19" cy="5" r="2" />
    <circle cx="5" cy="19" r="2" />
    <path d="M5 17A12 12 0 0 1 17 5" />
  </SvgBase>
);

export const Square: FC<IconProps> = ({ className }) => (
  <SvgBase className={className}>
    <rect x="4" y="4" width="16" height="16" rx="2" />
  </SvgBase>
);

export const Circle: FC<IconProps> = ({ className }) => (
  <SvgBase className={className}>
    <circle cx="12" cy="12" r="9" />
  </SvgBase>
);

export const Pentagon: FC<IconProps> = ({ className }) => (
  <SvgBase className={className}>
    <path d="M12 2l9.5 7-3.6 11H6.1L2.5 9 12 2z" />
  </SvgBase>
);

export const BoxSelect: FC<IconProps> = ({ className }) => (
  <SvgBase className={className}>
    <path d="M5 3a2 2 0 0 0-2 2M19 3a2 2 0 0 1 2 2M21 19a2 2 0 0 1-2 2M5 21a2 2 0 0 1-2-2M9 3h1M9 21h1M14 3h1M14 21h1M3 9v1M21 9v1M3 14v1M21 14v1" />
  </SvgBase>
);

export const Lasso: FC<IconProps> = ({ className }) => (
  <SvgBase className={className}>
    <path d="M7 22a5 5 0 0 1-2-4M3.3 14A6.8 6.8 0 0 1 2 10c0-4.4 4.5-8 10-8s10 3.6 10 8-4.5 8-10 8a12 12 0 0 1-5-1" />
    <circle cx="5" cy="16" r="2" />
  </SvgBase>
);

export const Wand2: FC<IconProps> = ({ className }) => (
  <SvgBase className={className}>
    <path d="m21.6 3.6-1.2-1.2a1.5 1.5 0 0 0-2.1 0L2.4 18.3a1.5 1.5 0 0 0 0 2.1l1.2 1.2a1.5 1.5 0 0 0 2.1 0L21.6 5.7a1.5 1.5 0 0 0 0-2.1zM14 7l3 3M5 6v4M3 8h4" />
  </SvgBase>
);

export const Move: FC<IconProps> = ({ className }) => (
  <SvgBase className={className}>
    <path d="m5 9-3 3 3 3M9 5l3-3 3 3M15 19l-3 3-3-3M19 9l3 3-3 3M2 12h20M12 2v20" />
  </SvgBase>
);

export const Grid: FC<IconProps> = ({ className }) => (
  <SvgBase className={className}>
    <rect x="3" y="3" width="18" height="18" rx="2" />
    <path d="M3 9h18M3 15h18M9 3v18M15 3v18" />
  </SvgBase>
);

export const Crop: FC<IconProps> = ({ className }) => (
  <SvgBase className={className}>
    <path d="M6 2v14a2 2 0 0 0 2 2h14M18 22V8a2 2 0 0 0-2-2H2" />
  </SvgBase>
);

export const Hand: FC<IconProps> = ({ className }) => (
  <SvgBase className={className}>
    <path d="M18 11V6a2 2 0 0 0-4 0v4M14 10V4a2 2 0 0 0-4 0v6M10 10.5V6a2 2 0 0 0-4 0v8M18 8a2 2 0 1 1 4 0v6a8 8 0 0 1-8 8h-2c-2.8 0-4.5-.9-5.9-2.3L3.3 17a2 2 0 0 1 2.8-2.8L8 16" />
  </SvgBase>
);

export const ArrowLeftRight: FC<IconProps> = ({ className }) => (
  <SvgBase className={className}>
    <path d="M8 3L4 7l4 4M4 7h16M16 21l4-4-4-4M20 17H4" />
  </SvgBase>
);

export const FlipHorizontal2: FC<IconProps> = ({ className }) => (
  <SvgBase className={className}>
    <path d="m3 7 5 5-5 5V7zM21 7l-5 5 5 5V7zM12 20v2M12 14v2M12 8v2M12 2v2" />
  </SvgBase>
);

export const FlipVertical2: FC<IconProps> = ({ className }) => (
  <SvgBase className={className}>
    <path d="m17 3-5 5-5-5h10zM17 21l-5-5-5 5h10zM4 12H2M10 12H8M16 12h-2M22 12h-2" />
  </SvgBase>
);

export const Magnet: FC<IconProps> = ({ className }) => (
  <SvgBase className={className}>
    <path d="m6 15-4-4 6.75-6.77a7.79 7.79 0 0 1 11 11L13 22l-4-4 6.39-6.36a2.14 2.14 0 0 0-3-3L6 15z" />
  </SvgBase>
);

export const RotateCw: FC<IconProps> = ({ className }) => (
  <SvgBase className={className}>
    <path d="M21 12a9 9 0 1 1-9-9c2.52 0 4.93 1 6.74 2.74L21 8M21 3v5h-5" />
  </SvgBase>
);

export const Stamp: FC<IconProps> = ({ className }) => (
  <SvgBase className={className}>
    <path d="M5 22h14M19.3 13.7A2.5 2.5 0 0 0 17.5 13h-11A2.5 2.5 0 0 0 4 15.5V17a1 1 0 0 0 1 1h14a1 1 0 0 0 1-1v-1.5c0-.66-.26-1.3-.7-1.8zM14 13V8.5C14 7 15 7 15 5a3 3 0 0 0-6 0c0 2 1 2 1 3.5V13" />
  </SvgBase>
);

export const Maximize2: FC<IconProps> = ({ className }) => (
  <SvgBase className={className}>
    <path d="M15 3h6v6M9 21H3v-6M21 3l-7 7M3 21l7-7" />
  </SvgBase>
);

export const SunMoon: FC<IconProps> = ({ className }) => (
  <SvgBase className={className}>
    <path d="M12 8a2.83 2.83 0 0 0 4 4 4 4 0 1 1-4-4zM12 2v2M12 20v2M4.9 4.9l1.4 1.4M17.7 17.7l1.4 1.4M2 12h2M20 12h2M6.3 17.7l-1.4 1.4M19.1 4.9l-1.4 1.4" />
  </SvgBase>
);

export const Trash2: FC<IconProps> = ({ className }) => (
  <SvgBase className={className}>
    <path d="M3 6h18M19 6v14c0 1-1 2-2 2H7c-1 0-2-1-2-2V6M8 6V4c0-1 1-2 2-2h4c1 0 2 1 2 2v2M10 11v6M14 11v6" />
  </SvgBase>
);

export const History: FC<IconProps> = ({ className }) => (
  <SvgBase className={className}>
    <path d="M3 12a9 9 0 1 0 9-9 9.75 9.75 0 0 0-6.74 2.74L3 8M3 3v5h5M12 7v5l4 2" />
  </SvgBase>
);

export const Play: FC<IconProps> = ({ className }) => (
  <SvgBase className={className}>
    <polygon points="6 3 20 12 6 21 6 3" />
  </SvgBase>
);

export const Pause: FC<IconProps> = ({ className }) => (
  <SvgBase className={className}>
    <rect x="6" y="4" width="4" height="16" rx="1" />
    <rect x="14" y="4" width="4" height="16" rx="1" />
  </SvgBase>
);

export const ChevronUp: FC<IconProps> = ({ className }) => (
  <SvgBase className={className}>
    <path d="m18 15-6-6-6 6" />
  </SvgBase>
);

export const ChevronDown: FC<IconProps> = ({ className }) => (
  <SvgBase className={className}>
    <path d="m6 9 6 6 6-6" />
  </SvgBase>
);

export const ChevronRight: FC<IconProps> = ({ className }) => (
  <SvgBase className={className}>
    <path d="m9 18 6-6-6-6" />
  </SvgBase>
);

export const Copy: FC<IconProps> = ({ className }) => (
  <SvgBase className={className}>
    <rect x="9" y="9" width="13" height="13" rx="2" />
    <path d="M5 15H4a2 2 0 0 1-2-2V4a2 2 0 0 1 2-2h9a2 2 0 0 1 2 2v1" />
  </SvgBase>
);

export const Eye: FC<IconProps> = ({ className }) => (
  <SvgBase className={className}>
    <path d="M2 12s3-7 10-7 10 7 10 7-3 7-10 7-10-7-10-7Z" />
    <circle cx="12" cy="12" r="3" />
  </SvgBase>
);

export const EyeOff: FC<IconProps> = ({ className }) => (
  <SvgBase className={className}>
    <path d="M9.88 9.88a3 3 0 1 0 4.24 4.24M10.73 5.08A10.43 10.43 0 0 1 12 5c7 0 10 7 10 7a13.16 13.16 0 0 1-1.67 2.68M6.61 6.61A13.52 13.52 0 0 0 2 12s3 7 10 7a9.74 9.74 0 0 0 5.39-1.61M2 2l20 20" />
  </SvgBase>
);

export const FolderPlus: FC<IconProps> = ({ className }) => (
  <SvgBase className={className}>
    <path d="M12 10v6M9 13h6M20 20a2 2 0 0 0 2-2V8a2 2 0 0 0-2-2h-7.9a2 2 0 0 1-1.69-.9L9.6 3.9A2 2 0 0 0 7.93 3H4a2 2 0 0 0-2 2v13a2 2 0 0 0 2 2Z" />
  </SvgBase>
);

export const ImagePlus: FC<IconProps> = ({ className }) => (
  <SvgBase className={className}>
    <path d="M16 5h6M19 2v6M21 11.5V19a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2V5a2 2 0 0 1 2-2h7.5" />
    <path d="m21 15-3.1-3.1a2 2 0 0 0-2.8 0L6 21" />
  </SvgBase>
);

export const Layers: FC<IconProps> = ({ className }) => (
  <SvgBase className={className}>
    <path d="m12.83 2.18a2 2 0 0 0-1.66 0L2.6 6.08a1 1 0 0 0 0 1.83l8.58 3.91a2 2 0 0 0 1.66 0l8.58-3.9a1 1 0 0 0 0-1.83Z" />
    <path d="m22 17.65-9.17 4.16a2 2 0 0 1-1.66 0L2 17.65M22 12.65l-9.17 4.16a2 2 0 0 1-1.66 0L2 12.65" />
  </SvgBase>
);

export const Link2: FC<IconProps> = ({ className }) => (
  <SvgBase className={className}>
    <path d="M9 17H7A5 5 0 0 1 7 7h2M15 7h2a5 5 0 1 1 0 10h-2M8 12h8" />
  </SvgBase>
);

export const Unlink: FC<IconProps> = ({ className }) => (
  <SvgBase className={className}>
    <path d="m18.84 12.25 1.72-1.71h-.02a5.004 5.004 0 0 0-.12-7.07 5.006 5.006 0 0 0-6.95 0l-1.72 1.71M5.17 11.75l-1.71 1.71a5.004 5.004 0 0 0 .12 7.07 5.006 5.006 0 0 0 6.95 0l1.71-1.71M8 2v3M2 8h3M16 19v3M19 16h3" />
  </SvgBase>
);

export const Lock: FC<IconProps> = ({ className }) => (
  <SvgBase className={className}>
    <rect x="3" y="11" width="18" height="11" rx="2" />
    <path d="M7 11V7a5 5 0 0 1 10 0v4" />
  </SvgBase>
);

export const Unlock: FC<IconProps> = ({ className }) => (
  <SvgBase className={className}>
    <rect x="3" y="11" width="18" height="11" rx="2" />
    <path d="M7 11V7a5 5 0 0 1 9.9-1" />
  </SvgBase>
);

export const Merge: FC<IconProps> = ({ className }) => (
  <SvgBase className={className}>
    <path d="m8 6 4-4 4 4M12 2v10.3a4 4 0 0 1-1.172 2.872L4 22M20 22l-5-5" />
  </SvgBase>
);

export const SkipBack: FC<IconProps> = ({ className }) => (
  <SvgBase className={className}>
    <polygon points="19 20 9 12 19 4 19 20" />
    <line x1="5" x2="5" y1="19" y2="5" />
  </SvgBase>
);

export const SkipForward: FC<IconProps> = ({ className }) => (
  <SvgBase className={className}>
    <polygon points="5 4 15 12 5 20 5 4" />
    <line x1="19" x2="19" y1="5" y2="19" />
  </SvgBase>
);

export const Tag: FC<IconProps> = ({ className }) => (
  <SvgBase className={className}>
    <path d="M12.586 2.586A2 2 0 0 0 11.172 2H4a2 2 0 0 0-2 2v7.172a2 2 0 0 0 .586 1.414l8.704 8.704a2.426 2.426 0 0 0 3.42 0l6.58-6.58a2.426 2.426 0 0 0 0-3.42z" />
    <circle cx="7.5" cy="7.5" r=".5" fill="currentColor" />
  </SvgBase>
);

export const Search: FC<IconProps> = ({ className }) => (
  <SvgBase className={className}>
    <circle cx="11" cy="11" r="8" />
    <path d="m21 21-4.3-4.3" />
  </SvgBase>
);
