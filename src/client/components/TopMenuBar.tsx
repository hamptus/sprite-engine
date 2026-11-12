import { type FC, Fragment, useLayoutEffect, useRef, useState } from 'hono/jsx/dom';
import {
  Command,
  Download,
  HelpCircle,
  Plus,
  Sparkles,
  Wifi,
  WifiOff,
  X,
} from './icons';
import type { ColorModeId } from '../wasm/engineClient';

export interface DocTabMeta {
  id: string;
  name: string;
  width: number;
  height: number;
  dirty: boolean;
}

interface MenuActionItem {
  label: string;
  shortcut?: string;
  onClick: () => void;
  disabled?: boolean;
  dividerAfter?: boolean;
}

interface TopMenuBarProps {
  tabs: DocTabMeta[];
  activeTabId: string;
  colorMode: ColorModeId;
  isOnline: boolean;
  swReady: boolean;
  zenMode: boolean;
  canUndo: boolean;
  canRedo: boolean;
  hasSelection: boolean;
  onSelectTab: (id: string) => void;
  onCloseTab: (id: string) => void;
  onRenameTab: (id: string, name: string) => void;
  onCommand: (commandId: string) => void;
  onSetColorMode: (mode: ColorModeId) => void;
}

export const TopMenuBar: FC<TopMenuBarProps> = ({
  tabs,
  activeTabId,
  colorMode,
  isOnline,
  swReady,
  zenMode,
  canUndo,
  canRedo,
  hasSelection,
  onSelectTab,
  onCloseTab,
  onRenameTab,
  onCommand,
  onSetColorMode,
}) => {
  const [openMenu, setOpenMenu] = useState<string | null>(null);
  const [editingTabId, setEditingTabId] = useState<string | null>(null);
  const [draftName, setDraftName] = useState('');
  const barRef = useRef<HTMLElement | null>(null);
  const renameInputRef = useRef<HTMLInputElement | null>(null);

  useLayoutEffect(() => {
    if (editingTabId !== null && renameInputRef.current) {
      renameInputRef.current.focus();
      renameInputRef.current.select();
    }
  }, [editingTabId]);

  useLayoutEffect(() => {
    const handleOutside = (e: MouseEvent) => {
      if (barRef.current && !barRef.current.contains(e.target as Node)) {
        setOpenMenu(null);
      }
    };
    window.addEventListener('mousedown', handleOutside);
    return () => window.removeEventListener('mousedown', handleOutside);
  }, []);

  const menus: Record<string, MenuActionItem[]> = {
    File: [
      { label: 'New Sprite...', shortcut: 'Alt+Shift+N', onClick: () => onCommand('file.new') },
      {
        label: 'Open File (.aseprite, .png, .gif)...',
        shortcut: 'Cmd/Ctrl+O',
        onClick: () => onCommand('file.open'),
      },
      {
        label: 'Import Sprite Sheet Grid...',
        onClick: () => onCommand('file.importSpritesheet'),
        dividerAfter: true,
      },
      {
        label: 'Quick Download .aseprite',
        shortcut: 'Cmd/Ctrl+S',
        onClick: () => onCommand('file.exportAseprite'),
      },
      {
        label: 'Export Center (PNG / Sheet / GIF / SVG)...',
        shortcut: 'Cmd/Ctrl+Shift+E',
        onClick: () => onCommand('file.exportCenter'),
      },
    ],
    Edit: [
      { label: 'Undo', shortcut: 'Cmd/Ctrl+Z', disabled: !canUndo, onClick: () => onCommand('edit.undo') },
      {
        label: 'Redo',
        shortcut: 'Cmd/Ctrl+Shift+Z',
        disabled: !canRedo,
        onClick: () => onCommand('edit.redo'),
        dividerAfter: true,
      },
      { label: 'Cut', shortcut: 'Cmd/Ctrl+X', onClick: () => onCommand('edit.cut') },
      { label: 'Copy', shortcut: 'Cmd/Ctrl+C', onClick: () => onCommand('edit.copy') },
      {
        label: 'Copy Merged',
        shortcut: 'Cmd/Ctrl+Shift+C',
        onClick: () => onCommand('edit.copyMerged'),
      },
      {
        label: 'Paste (Floating Transform)',
        shortcut: 'Cmd/Ctrl+V',
        onClick: () => onCommand('edit.paste'),
        dividerAfter: true,
      },
      {
        label: 'Clear Selected Pixels',
        shortcut: 'Del',
        onClick: () => onCommand('edit.deletePixels'),
      },
      {
        label: 'Capture Selection as Custom Brush',
        shortcut: 'Cmd/Ctrl+B',
        disabled: !hasSelection,
        onClick: () => onCommand('edit.captureBrush'),
      },
    ],
    Sprite: [
      {
        label: 'Resize Sprite / Canvas Size...',
        onClick: () => onCommand('sprite.resize'),
      },
      {
        label: 'Trim Transparent Borders',
        onClick: () => onCommand('sprite.trim'),
        dividerAfter: true,
      },
      {
        label: 'Flip Sprite Horizontal',
        shortcut: 'Shift+H',
        onClick: () => onCommand('sprite.flipH'),
      },
      {
        label: 'Flip Sprite Vertical',
        shortcut: 'Shift+V',
        onClick: () => onCommand('sprite.flipV'),
      },
      {
        label: 'Rotate 90° Clockwise',
        onClick: () => onCommand('sprite.rotate90CW'),
        dividerAfter: true,
      },
      {
        label: `${colorMode === 'rgba' ? '✓ ' : ''}Color Mode: RGBA`,
        onClick: () => onSetColorMode('rgba'),
      },
      {
        label: `${colorMode === 'indexed' ? '✓ ' : ''}Color Mode: Indexed Palette`,
        onClick: () => onSetColorMode('indexed'),
      },
      {
        label: `${colorMode === 'grayscale' ? '✓ ' : ''}Color Mode: Grayscale`,
        onClick: () => onSetColorMode('grayscale'),
      },
    ],
    Select: [
      { label: 'Select All', shortcut: 'Cmd/Ctrl+A', onClick: () => onCommand('select.all') },
      { label: 'Deselect', shortcut: 'Cmd/Ctrl+D', onClick: () => onCommand('select.deselect') },
      {
        label: 'Invert Selection',
        shortcut: 'Cmd/Ctrl+Shift+I',
        onClick: () => onCommand('select.invert'),
        dividerAfter: true,
      },
      {
        label: 'Expand Selection (+1 px)',
        disabled: !hasSelection,
        onClick: () => onCommand('select.expand1'),
      },
      {
        label: 'Contract Selection (-1 px)',
        disabled: !hasSelection,
        onClick: () => onCommand('select.contract1'),
      },
      {
        label: 'Selection Outline Border (1 px)',
        disabled: !hasSelection,
        onClick: () => onCommand('select.border1'),
      },
    ],
    FX: [
      {
        label: 'Pixel Outline (Aseprite Shift+O)...',
        shortcut: 'Shift+O',
        onClick: () => onCommand('fx.outline'),
      },
      {
        label: 'Color Adjustments & Convolution...',
        shortcut: 'Cmd/Ctrl+U',
        onClick: () => onCommand('fx.adjustments'),
      },
    ],
    View: [
      { label: 'Zoom In', shortcut: '+', onClick: () => onCommand('view.zoomIn') },
      { label: 'Zoom Out', shortcut: '-', onClick: () => onCommand('view.zoomOut') },
      { label: 'Fit in Viewport', shortcut: '0', onClick: () => onCommand('view.zoomFit'), dividerAfter: true },
      {
        label: 'Toggle Pixel Grid',
        shortcut: "Cmd/Ctrl+'",
        onClick: () => onCommand('view.pixelGrid'),
      },
      {
        label: 'Cycle Seamless Tiled Mode',
        onClick: () => onCommand('view.tiledMode'),
      },
      {
        label: `${zenMode ? '✓ ' : ''}Zen Focus Mode`,
        shortcut: 'Tab',
        onClick: () => onCommand('view.zenMode'),
        dividerAfter: true,
      },
      {
        label: 'Keyboard Shortcuts...',
        shortcut: '?',
        onClick: () => onCommand('view.shortcuts'),
      },
    ],
  };

  const commitRename = (id: string) => {
    if (draftName.trim()) {
      onRenameTab(id, draftName.trim());
    }
    setEditingTabId(null);
  };

  return (
    <header
      ref={barRef}
      className="h-10 bg-zinc-950 border-b border-zinc-800/90 flex items-center justify-between px-2.5 gap-2 shrink-0 z-30"
    >
      <div className="flex items-center gap-1 shrink-0">
        <div className="flex items-center gap-1.5 px-2 py-1 rounded-md bg-indigo-500/10 border border-indigo-500/25 mr-1">
          <Sparkles className="w-3.5 h-3.5 text-indigo-400" />
          <span className="text-xs font-semibold tracking-tight text-zinc-100">SpriteStudio</span>
          <span className="text-[10px] font-mono text-indigo-300/90 bg-indigo-500/15 px-1 rounded">
            WASM
          </span>
        </div>

        {Object.entries(menus).map(([menuName, items]) => (
          <div key={menuName} className="relative">
            <button
              type="button"
              data-testid={`menu-${menuName.toLowerCase()}`}
              onClick={() => setOpenMenu((cur) => (cur === menuName ? null : menuName))}
              onMouseEnter={() => {
                if (openMenu !== null) setOpenMenu(menuName);
              }}
              className={`px-2 py-1 rounded text-xs font-medium transition-colors ${
                openMenu === menuName
                  ? 'bg-zinc-800 text-white'
                  : 'text-zinc-300 hover:bg-zinc-900 hover:text-zinc-100'
              }`}
            >
              {menuName}
            </button>

            {openMenu === menuName && (
              <div className="absolute left-0 top-full mt-1 w-64 rounded-lg bg-zinc-900 border border-zinc-700/90 shadow-2xl py-1 z-50">
                {items.map((item) => (
                  <Fragment key={item.label}>
                    <button
                      type="button"
                      disabled={item.disabled}
                      onClick={() => {
                        setOpenMenu(null);
                        item.onClick();
                      }}
                      className="w-full px-3 py-1.5 text-left text-xs flex items-center justify-between gap-3 text-zinc-200 hover:bg-indigo-600 hover:text-white disabled:opacity-40 disabled:pointer-events-none transition-colors"
                    >
                      <span className="truncate">{item.label}</span>
                      {item.shortcut && (
                        <span className="text-[10px] font-mono text-zinc-400 shrink-0">
                          {item.shortcut}
                        </span>
                      )}
                    </button>
                    {item.dividerAfter && <div className="my-1 border-t border-zinc-800" />}
                  </Fragment>
                ))}
              </div>
            )}
          </div>
        ))}
      </div>

      <div className="flex items-center gap-1 overflow-x-auto min-w-0 flex-1 px-1">
        {tabs.map((tab) => {
          const active = tab.id === activeTabId;
          return (
            <div
              key={tab.id}
              data-testid={`doc-tab-${tab.id}`}
              onClick={() => onSelectTab(tab.id)}
              onDoubleClick={() => {
                setEditingTabId(tab.id);
                setDraftName(tab.name);
              }}
              className={`group flex items-center gap-1.5 h-7 px-2.5 rounded-md text-xs cursor-pointer border transition-colors shrink-0 max-w-48 ${
                active
                  ? 'bg-zinc-800/95 border-zinc-700 text-zinc-100 shadow-xs'
                  : 'bg-zinc-900/50 border-zinc-800/60 text-zinc-400 hover:text-zinc-200 hover:bg-zinc-900'
              }`}
            >
              {editingTabId === tab.id ? (
                <input
                  ref={renameInputRef}
                  value={draftName}
                  onClick={(e) => e.stopPropagation()}
                  onChange={(e) => setDraftName((e.currentTarget as HTMLInputElement).value)}
                  onBlur={() => commitRename(tab.id)}
                  onKeyDown={(e) => {
                    if (e.key === 'Enter') commitRename(tab.id);
                    if (e.key === 'Escape') setEditingTabId(null);
                  }}
                  className="bg-zinc-950 text-zinc-100 text-xs px-1 rounded border border-indigo-500 outline-none w-24"
                />
              ) : (
                <>
                  {tab.dirty && (
                    <span
                      aria-label="Unsaved changes"
                      title="Modified since last export"
                      className="w-1.5 h-1.5 rounded-full bg-indigo-400 shrink-0"
                    />
                  )}
                  <span className="truncate font-medium">{tab.name}</span>
                  <span className="text-[10px] font-mono text-zinc-500 tabular-nums">
                    {tab.width}×{tab.height}
                  </span>
                </>
              )}
              {tabs.length > 1 && (
                <button
                  type="button"
                  aria-label={`Close ${tab.name}`}
                  onClick={(e) => {
                    e.stopPropagation();
                    onCloseTab(tab.id);
                  }}
                  className="p-0.5 rounded hover:bg-zinc-700 text-zinc-500 hover:text-zinc-200"
                >
                  <X className="w-3 h-3" />
                </button>
              )}
            </div>
          );
        })}

        <button
          type="button"
          title="New Sprite (Alt+Shift+N)"
          data-testid="new-sprite-tab-btn"
          onClick={() => onCommand('file.new')}
          className="h-7 w-7 flex items-center justify-center rounded-md border border-zinc-800 bg-zinc-900/60 hover:bg-zinc-800 text-zinc-400 hover:text-zinc-100 shrink-0"
        >
          <Plus className="w-3.5 h-3.5" />
        </button>
      </div>

      <div className="flex items-center gap-1.5 shrink-0">
        <div
          data-testid="offline-status-badge"
          title={
            isOnline
              ? swReady
                ? 'Offline Service Worker & IndexedDB active — works 100% offline'
                : 'Local Rust WASM active'
              : 'Running completely offline via cached WASM + IndexedDB'
          }
          className={`flex items-center gap-1 px-2 py-0.5 rounded-full text-[11px] font-medium border ${
            isOnline
              ? 'bg-emerald-500/10 border-emerald-500/30 text-emerald-300'
              : 'bg-amber-500/15 border-amber-500/40 text-amber-300'
          }`}
        >
          {isOnline ? <Wifi className="w-3 h-3" /> : <WifiOff className="w-3 h-3" />}
          <span>{isOnline ? (swReady ? 'Offline Ready' : 'Local WASM') : 'Offline Mode'}</span>
        </div>

        <button
          type="button"
          data-testid="open-command-palette"
          onClick={() => onCommand('view.commandPalette')}
          title="Command Palette (Cmd/Ctrl+K)"
          className="h-7 px-2 rounded-md bg-zinc-900 hover:bg-zinc-800 border border-zinc-800 text-zinc-300 text-xs flex items-center gap-1.5 transition-colors"
        >
          <Command className="w-3.5 h-3.5 text-zinc-400" />
          <span className="hidden xl:inline text-zinc-400">Commands</span>
          <kbd className="text-[10px] font-mono text-zinc-500 bg-zinc-950 px-1 rounded">⌘K</kbd>
        </button>

        <button
          type="button"
          onClick={() => onCommand('view.shortcuts')}
          title="Keyboard Shortcuts (?)"
          className="h-7 w-7 rounded-md bg-zinc-900 hover:bg-zinc-800 border border-zinc-800 text-zinc-400 hover:text-zinc-100 flex items-center justify-center transition-colors"
        >
          <HelpCircle className="w-3.5 h-3.5" />
        </button>

        <button
          type="button"
          data-testid="open-export-modal"
          onClick={() => onCommand('file.exportCenter')}
          className="h-7 px-2.5 rounded-md bg-indigo-600 hover:bg-indigo-500 text-white text-xs font-medium flex items-center gap-1.5 shadow-xs transition-colors"
        >
          <Download className="w-3.5 h-3.5" />
          <span>Export</span>
        </button>
      </div>
    </header>
  );
};
