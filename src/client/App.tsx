import React, { useCallback, useEffect, useMemo, useRef, useState } from 'react';
import { TopMenuBar, type DocTabMeta } from './components/TopMenuBar';
import { ToolRail } from './components/ToolRail';
import { ToolOptionsBar } from './components/ToolOptionsBar';
import { CanvasViewport } from './components/CanvasViewport';
import { ColorPalettePanel } from './components/ColorPalettePanel';
import { MiniPreviewPanel } from './components/MiniPreviewPanel';
import { TimelineDock } from './components/TimelineDock';
import { NewSpriteModal } from './components/modals/NewSpriteModal';
import { ResizeSpriteModal } from './components/modals/ResizeSpriteModal';
import { AdjustmentsModal, type FxTabKind } from './components/modals/AdjustmentsModal';
import { ExportModal } from './components/modals/ExportModal';
import { ImportSpritesheetModal } from './components/modals/ImportSpritesheetModal';
import { CommandPaletteModal } from './components/modals/CommandPaletteModal';
import { ShortcutsModal } from './components/modals/ShortcutsModal';
import {
  createDefaultToolSettings,
  ensureWasmInitialized,
  SpriteTabSession,
  type ColorModeId,
  type TiledModeId,
  type ToolId,
  type ToolSettings,
} from './wasm/engineClient';
import { WorkspaceDatabase } from './storage/workspaceDb';
import { matchShortcut } from './shortcuts/keybindings';
import { downloadBinaryFile, sanitizeFilename } from './utils/fileDownload';

type ActiveModal =
  | null
  | { kind: 'newSprite' }
  | { kind: 'resizeSprite' }
  | { kind: 'fx'; tab: FxTabKind }
  | { kind: 'export' }
  | { kind: 'importSheet' }
  | { kind: 'commandPalette' }
  | { kind: 'shortcuts' };

interface AppProps {
  swReady?: boolean;
}

export const App: React.FC<AppProps> = ({ swReady = false }) => {
  const dbRef = useRef<WorkspaceDatabase | null>(null);
  const fileOpenInputRef = useRef<HTMLInputElement>(null);

  const [booting, setBooting] = useState(true);
  const [bootError, setBootError] = useState<string | null>(null);
  const [sessions, setSessions] = useState<SpriteTabSession[]>([]);
  const [activeDocId, setActiveDocId] = useState<string>('');
  const [revision, setRevision] = useState(0);

  const [settings, setSettings] = useState<ToolSettings>(() => createDefaultToolSettings());
  const [checkerboard, setCheckerboard] = useState<'dark' | 'light'>('dark');
  const [zoom, setZoom] = useState(14);
  const [pan, setPan] = useState<{ x: number; y: number }>({ x: 0, y: 0 });
  const [zenMode, setZenMode] = useState(false);
  const [isPlaying, setIsPlaying] = useState(false);
  const [activeModal, setActiveModal] = useState<ActiveModal>(null);
  const [fxPreviewRgba, setFxPreviewRgba] = useState<Uint8Array | null>(null);
  const [isOnline, setIsOnline] = useState<boolean>(() =>
    typeof navigator !== 'undefined' ? navigator.onLine : true
  );
  const [toastMsg, setToastMsg] = useState<string | null>(null);

  const showToast = useCallback((msg: string) => {
    setToastMsg(msg);
    window.setTimeout(() => {
      setToastMsg((cur) => (cur === msg ? null : cur));
    }, 2400);
  }, []);

  // Online / Offline event listener
  useEffect(() => {
    const onOnline = () => setIsOnline(true);
    const onOffline = () => setIsOnline(false);
    window.addEventListener('online', onOnline);
    window.addEventListener('offline', onOffline);
    return () => {
      window.removeEventListener('online', onOnline);
      window.removeEventListener('offline', onOffline);
    };
  }, []);

  const persistSessionNow = useCallback(
    async (
      tabSession: SpriteTabSession,
      allSessions: SpriteTabSession[],
      currentActiveId: string,
      primary: string,
      secondary: string,
      board: 'dark' | 'light'
    ) => {
      const db = dbRef.current;
      if (!db) return;
      try {
        await db.saveDocument({
          id: tabSession.id,
          name: tabSession.state.name,
          width: tabSession.state.width,
          height: tabSession.state.height,
          frameCount: tabSession.state.frames.length,
          updatedAt: Date.now(),
          thumbnailDataUrl: tabSession.generateThumbnailDataUrl(),
          projectBytes: tabSession.saveProjectBytes(),
        });
        await db.saveSessionPrefs({
          openDocIds: allSessions.map((s) => s.id),
          activeDocId: currentActiveId,
          primaryColor: primary,
          secondaryColor: secondary,
          checkerboard: board,
        });
      } catch {
        // Non-fatal in private browsing contexts where IndexedDB quota is restricted
      }
    },
    []
  );

  // Boot WASM + Restore IndexedDB Workspace
  useEffect(() => {
    let cancelled = false;
    (async () => {
      try {
        await ensureWasmInitialized();
        const db = new WorkspaceDatabase();
        dbRef.current = db;

        let restoredSessions: SpriteTabSession[] = [];
        let initialActiveId = '';

        try {
          const prefs = await db.loadSessionPrefs();
          if (prefs) {
            setSettings((prev) => ({
              ...prev,
              primary: prefs.primaryColor || prev.primary,
              secondary: prefs.secondaryColor || prev.secondary,
            }));
            setCheckerboard(prefs.checkerboard || 'dark');

            for (const docId of prefs.openDocIds) {
              const record = await db.getDocument(docId);
              if (record && record.projectBytes.byteLength > 0) {
                restoredSessions.push(
                  SpriteTabSession.fromProjectBytes(record.id, record.projectBytes)
                );
              }
            }
            if (
              prefs.activeDocId &&
              restoredSessions.some((s) => s.id === prefs.activeDocId)
            ) {
              initialActiveId = prefs.activeDocId;
            }
          }
        } catch {
          restoredSessions = [];
        }

        if (restoredSessions.length === 0) {
          const starter = SpriteTabSession.createStarter('doc-starter', 'Arcane Crystal');
          restoredSessions = [starter];
          initialActiveId = starter.id;
          await persistSessionNow(
            starter,
            restoredSessions,
            starter.id,
            '#38BDF8FF',
            '#1E1B4BFF',
            'dark'
          );
        } else if (!initialActiveId) {
          initialActiveId = restoredSessions[0].id;
        }

        if (!cancelled) {
          setSessions(restoredSessions);
          setActiveDocId(initialActiveId);
          const active =
            restoredSessions.find((s) => s.id === initialActiveId) ?? restoredSessions[0];
          const fitZ = Math.max(
            2,
            Math.min(20, Math.floor(460 / Math.max(active.state.width, active.state.height)))
          );
          setZoom(fitZ);
          setBooting(false);
        }
      } catch (err) {
        if (!cancelled) {
          setBootError(err instanceof Error ? err.message : String(err));
          setBooting(false);
        }
      }
    })();

    return () => {
      cancelled = true;
    };
  }, [persistSessionNow]);

  const activeSession = useMemo(
    () => sessions.find((s) => s.id === activeDocId) ?? sessions[0] ?? null,
    [activeDocId, sessions]
  );

  // Subscribe to active WASM session mutations & debounce IndexedDB auto-save
  useEffect(() => {
    if (!activeSession) return;
    let saveTimer: number | null = null;

    const unsub = activeSession.subscribe(() => {
      setRevision((r) => r + 1);
      if (saveTimer !== null) {
        window.clearTimeout(saveTimer);
      }
      saveTimer = window.setTimeout(() => {
        void persistSessionNow(
          activeSession,
          sessions,
          activeSession.id,
          settings.primary,
          settings.secondary,
          checkerboard
        );
      }, 160);
    });

    return () => {
      unsub();
      if (saveTimer !== null) {
        window.clearTimeout(saveTimer);
      }
    };
  }, [
    activeSession,
    checkerboard,
    persistSessionNow,
    sessions,
    settings.primary,
    settings.secondary,
  ]);

  // Persist color / checkerboard / tab switches promptly
  useEffect(() => {
    if (!activeSession || sessions.length === 0) return;
    const t = window.setTimeout(() => {
      void persistSessionNow(
        activeSession,
        sessions,
        activeSession.id,
        settings.primary,
        settings.secondary,
        checkerboard
      );
    }, 200);
    return () => window.clearTimeout(t);
  }, [
    activeSession,
    checkerboard,
    persistSessionNow,
    sessions,
    settings.primary,
    settings.secondary,
  ]);

  // Timeline playback loop
  useEffect(() => {
    if (!isPlaying || !activeSession || activeSession.state.frames.length <= 1) {
      return;
    }
    const curFrame = activeSession.state.activeFrame;
    const dur = Math.max(20, activeSession.state.frames[curFrame]?.durationMs ?? 100);
    const id = window.setTimeout(() => {
      const next = (curFrame + 1) % activeSession.state.frames.length;
      activeSession.setActiveFrame(next);
    }, dur);
    return () => window.clearTimeout(id);
  }, [activeSession, isPlaying, revision]);

  const fitCanvasInViewport = useCallback(
    (targetSession?: SpriteTabSession) => {
      const s = targetSession ?? activeSession;
      if (!s) return;
      const maxDim = Math.max(s.state.width, s.state.height, 1);
      const nextZ = Math.max(1, Math.min(28, Math.floor(480 / maxDim)));
      setZoom(nextZ);
      setPan({ x: 0, y: 0 });
    },
    [activeSession]
  );

  const updateSettings = useCallback((patch: Partial<ToolSettings>) => {
    setSettings((prev) => ({ ...prev, ...patch }));
  }, []);

  const swapColors = useCallback(() => {
    setSettings((prev) => ({
      ...prev,
      primary: prev.secondary,
      secondary: prev.primary,
    }));
  }, []);

  const openFilesIntoTabs = useCallback(
    async (fileList: FileList | File[]) => {
      const files = Array.from(fileList);
      for (const file of files) {
        try {
          const bytes = new Uint8Array(await file.arrayBuffer());
          const newId = `doc-${Date.now()}-${Math.random().toString(36).slice(2, 6)}`;
          const loaded = SpriteTabSession.fromFileBytes(newId, file.name, bytes);
          setSessions((prev) => {
            const next = [...prev, loaded];
            void persistSessionNow(
              loaded,
              next,
              loaded.id,
              settings.primary,
              settings.secondary,
              checkerboard
            );
            return next;
          });
          setActiveDocId(loaded.id);
          fitCanvasInViewport(loaded);
          showToast(`Opened ${file.name} (${loaded.state.width}×${loaded.state.height})`);
        } catch (err) {
          showToast(`Import failed: ${err instanceof Error ? err.message : String(err)}`);
        }
      }
    },
    [checkerboard, fitCanvasInViewport, persistSessionNow, settings.primary, settings.secondary, showToast]
  );

  const selectTool = useCallback((tool: ToolId) => {
    setSettings((prev) => ({
      ...prev,
      tool,
      ink:
        tool === 'shading'
          ? 'Shading'
          : tool === 'color_replacer'
            ? 'ColorReplacer'
            : prev.ink === 'Shading' || prev.ink === 'ColorReplacer'
              ? 'Simple'
              : prev.ink,
    }));
  }, []);

  const executeCommand = useCallback(
    (commandId: string) => {
      if (!activeSession) return;

      switch (commandId) {
        case 'file.new':
          setActiveModal({ kind: 'newSprite' });
          break;
        case 'file.open':
          fileOpenInputRef.current?.click();
          break;
        case 'file.importSpritesheet':
          setActiveModal({ kind: 'importSheet' });
          break;
        case 'file.exportCenter':
          setActiveModal({ kind: 'export' });
          break;
        case 'file.exportAseprite':
          downloadBinaryFile(
            `${sanitizeFilename(activeSession.state.name)}.aseprite`,
            activeSession.exportAseprite(),
            'application/octet-stream'
          );
          showToast('Saved .aseprite binary');
          break;

        case 'edit.undo':
          activeSession.undo();
          break;
        case 'edit.redo':
          activeSession.redo();
          break;
        case 'edit.cut':
          activeSession.cutSelection();
          break;
        case 'edit.copy':
          activeSession.copySelection(false);
          showToast('Copied selection');
          break;
        case 'edit.copyMerged':
          activeSession.copySelection(true);
          showToast('Copied merged selection');
          break;
        case 'edit.paste':
          try {
            activeSession.pasteClipboard();
            selectTool('move');
          } catch {
            showToast('Clipboard is empty — copy a selection first');
          }
          break;
        case 'edit.deletePixels':
          activeSession.deleteSelectionPixels();
          break;
        case 'edit.captureBrush':
          try {
            activeSession.captureBrushFromSelection();
            selectTool('pencil');
            showToast('Captured custom stamp brush');
          } catch {
            showToast('Make a non-empty selection first');
          }
          break;

        // Tools
        case 'tool.pencil':
          selectTool('pencil');
          break;
        case 'tool.spray':
          selectTool('spray');
          break;
        case 'tool.eraser':
          selectTool('eraser');
          break;
        case 'tool.colorReplacer':
          selectTool('color_replacer');
          break;
        case 'tool.shading':
          selectTool('shading');
          break;
        case 'tool.eyedropper':
          selectTool('eyedropper');
          break;
        case 'tool.bucket':
          selectTool('bucket');
          break;
        case 'tool.gradient':
          selectTool('gradient');
          break;
        case 'tool.line':
          selectTool('line');
          break;
        case 'tool.curve':
          selectTool('curve');
          break;
        case 'tool.rect':
          selectTool('rect');
          break;
        case 'tool.filledRect':
          selectTool('filled_rect');
          break;
        case 'tool.ellipse':
          selectTool('ellipse');
          break;
        case 'tool.filledEllipse':
          selectTool('filled_ellipse');
          break;
        case 'tool.contour':
          selectTool('contour');
          break;
        case 'tool.jumble':
          selectTool('jumble');
          break;
        case 'tool.selectRect':
          selectTool('select_rect');
          break;
        case 'tool.selectEllipse':
          selectTool('select_ellipse');
          break;
        case 'tool.selectLasso':
          selectTool('select_lasso');
          break;
        case 'tool.magicWand':
          selectTool('magic_wand');
          break;
        case 'tool.move':
          selectTool('move');
          break;
        case 'tool.slice':
          selectTool('slice');
          break;
        case 'tool.tilePaint':
          selectTool('tile_paint');
          break;
        case 'tool.hand':
          selectTool('hand');
          break;
        case 'tool.swapColors':
          swapColors();
          break;
        case 'tool.brushSmaller':
          setSettings((p) => ({ ...p, brushSize: Math.max(1, p.brushSize - 1) }));
          break;
        case 'tool.brushLarger':
          setSettings((p) => ({ ...p, brushSize: Math.min(64, p.brushSize + 1) }));
          break;

        // Selection
        case 'select.all':
          activeSession.selectAll();
          break;
        case 'select.deselect':
          activeSession.deselect();
          break;
        case 'select.invert':
          activeSession.invertSelection();
          break;
        case 'select.expand1':
          activeSession.modifySelection('expand', 1);
          break;
        case 'select.contract1':
          activeSession.modifySelection('contract', 1);
          break;
        case 'select.border1':
          activeSession.modifySelection('border', 1);
          break;

        // Sprite
        case 'sprite.resize':
          setActiveModal({ kind: 'resizeSprite' });
          break;
        case 'sprite.trim':
          activeSession.trimSprite();
          fitCanvasInViewport(activeSession);
          break;
        case 'sprite.flipH':
          activeSession.flip(true, 'sprite');
          break;
        case 'sprite.flipV':
          activeSession.flip(false, 'sprite');
          break;
        case 'sprite.rotate90CW':
          activeSession.rotate90(true, 'sprite');
          break;

        // Layer & Frame
        case 'layer.newImage':
          activeSession.addImageLayer(`Layer ${activeSession.state.layers.length + 1}`);
          break;
        case 'layer.newTilemap':
          activeSession.addTilemapLayer(`Tilemap ${activeSession.state.layers.length + 1}`, 8, 8);
          selectTool('tile_paint');
          break;
        case 'frame.new': {
          const idx = activeSession.addFrame(100);
          activeSession.setActiveFrame(idx);
          break;
        }
        case 'frame.prev': {
          const total = activeSession.state.frames.length;
          activeSession.setActiveFrame((activeSession.state.activeFrame - 1 + total) % total);
          break;
        }
        case 'frame.next': {
          const total = activeSession.state.frames.length;
          activeSession.setActiveFrame((activeSession.state.activeFrame + 1) % total);
          break;
        }
        case 'frame.playToggle':
          if (activeSession.state.floating) {
            activeSession.commitFloating();
          } else {
            setIsPlaying((p) => !p);
          }
          break;
        case 'frame.onionSkin':
          activeSession.setOnionSkin(
            !activeSession.state.onionSkin.enabled,
            activeSession.state.onionSkin.prevFrames,
            activeSession.state.onionSkin.nextFrames,
            activeSession.state.onionSkin.baseOpacity,
            activeSession.state.onionSkin.tintMode === 'RedBlue',
            activeSession.state.onionSkin.inFront
          );
          break;

        // FX
        case 'fx.outline':
          setActiveModal({ kind: 'fx', tab: 'outline' });
          break;
        case 'fx.adjustments':
          setActiveModal({ kind: 'fx', tab: 'hsv' });
          break;

        // View
        case 'view.zoomIn':
          setZoom((z) => Math.min(64, Math.ceil(z * 1.4)));
          break;
        case 'view.zoomOut':
          setZoom((z) => Math.max(1, Math.floor(z / 1.4)));
          break;
        case 'view.zoomFit':
          fitCanvasInViewport(activeSession);
          break;
        case 'view.pixelGrid':
          activeSession.setGrid({
            ...activeSession.state.grid,
            pixelGridVisible: !activeSession.state.grid.pixelGridVisible,
          });
          break;
        case 'view.tiledMode': {
          const cycle: TiledModeId[] = ['none', 'both', 'x', 'y'];
          const next =
            cycle[(cycle.indexOf(activeSession.state.tiledMode) + 1) % cycle.length];
          activeSession.setTiledMode(next);
          break;
        }
        case 'view.zenMode':
          setZenMode((z) => !z);
          break;
        case 'view.commandPalette':
          setActiveModal((m) =>
            m?.kind === 'commandPalette' ? null : { kind: 'commandPalette' }
          );
          break;
        case 'view.shortcuts':
          setActiveModal((m) => (m?.kind === 'shortcuts' ? null : { kind: 'shortcuts' }));
          break;
      }
    },
    [activeSession, fitCanvasInViewport, selectTool, showToast, swapColors]
  );

  // Global keyboard shortcuts
  useEffect(() => {
    const onKeyDown = (e: KeyboardEvent) => {
      if (e.key === 'Escape') {
        if (activeModal) {
          setFxPreviewRgba(null);
          setActiveModal(null);
          return;
        }
        if (activeSession?.state.floating) {
          activeSession.cancelFloating();
          return;
        }
      }

      const target = e.target as HTMLElement | null;
      const isEditable =
        target instanceof HTMLInputElement ||
        target instanceof HTMLTextAreaElement ||
        target instanceof HTMLSelectElement ||
        Boolean(target?.isContentEditable);

      if (isEditable && !(e.metaKey || e.ctrlKey)) {
        return;
      }

      const cmd = matchShortcut(e);
      if (cmd) {
        e.preventDefault();
        executeCommand(cmd);
      }
    };

    window.addEventListener('keydown', onKeyDown);
    return () => window.removeEventListener('keydown', onKeyDown);
  }, [activeModal, activeSession, executeCommand]);

  // Drag-and-drop file import anywhere onto workspace
  useEffect(() => {
    const onDragOver = (e: DragEvent) => {
      e.preventDefault();
    };
    const onDrop = (e: DragEvent) => {
      e.preventDefault();
      if (e.dataTransfer?.files && e.dataTransfer.files.length > 0) {
        void openFilesIntoTabs(e.dataTransfer.files);
      }
    };
    window.addEventListener('dragover', onDragOver);
    window.addEventListener('drop', onDrop);
    return () => {
      window.removeEventListener('dragover', onDragOver);
      window.removeEventListener('drop', onDrop);
    };
  }, [openFilesIntoTabs]);

  if (booting) {
    return (
      <div className="h-screen w-screen bg-zinc-950 flex flex-col items-center justify-center gap-3 text-zinc-300">
        <div className="w-8 h-8 rounded-full border-2 border-indigo-500 border-t-transparent animate-spin" />
        <p className="text-xs font-mono tracking-wide">Initializing Rust WebAssembly Engine...</p>
      </div>
    );
  }

  if (bootError || !activeSession) {
    return (
      <div className="h-screen w-screen bg-zinc-950 flex flex-col items-center justify-center gap-2 p-6 text-center">
        <h1 className="text-base font-semibold text-red-400">Engine Initialization Failed</h1>
        <p className="text-xs font-mono text-zinc-400 max-w-md">{bootError ?? 'No session'}</p>
      </div>
    );
  }

  const tabsMeta: DocTabMeta[] = sessions.map((s) => ({
    id: s.id,
    name: s.state.name,
    width: s.state.width,
    height: s.state.height,
    dirty: s.dirty,
  }));

  const handleCloseTab = (id: string) => {
    if (sessions.length <= 1) return;
    const victim = sessions.find((s) => s.id === id);
    const remaining = sessions.filter((s) => s.id !== id);
    setSessions(remaining);
    if (activeDocId === id) {
      setActiveDocId(remaining[0].id);
    }
    if (victim) {
      victim.dispose();
      void dbRef.current?.deleteDocument(id);
    }
  };

  return (
    <div
      data-testid="spritestudio-app"
      data-sw-ready={swReady ? 'true' : 'false'}
      className="h-screen w-screen bg-zinc-950 text-zinc-100 flex flex-col overflow-hidden"
    >
      {/* Hidden File Input for Open File (.aseprite / .png / .gif / .spritestudio) */}
      <input
        ref={fileOpenInputRef}
        type="file"
        multiple
        data-testid="open-file-input"
        accept=".ase,.aseprite,.png,.gif,.spritestudio"
        onChange={(e) => {
          if (e.target.files && e.target.files.length > 0) {
            void openFilesIntoTabs(e.target.files);
            e.target.value = '';
          }
        }}
        className="hidden"
      />

      <TopMenuBar
        tabs={tabsMeta}
        activeTabId={activeSession.id}
        colorMode={activeSession.state.colorMode}
        isOnline={isOnline}
        swReady={swReady}
        zenMode={zenMode}
        canUndo={activeSession.state.canUndo}
        canRedo={activeSession.state.canRedo}
        hasSelection={activeSession.state.selection.active}
        onSelectTab={(id) => {
          setActiveDocId(id);
          const found = sessions.find((s) => s.id === id);
          if (found) fitCanvasInViewport(found);
        }}
        onCloseTab={handleCloseTab}
        onRenameTab={(id, name) => {
          const s = sessions.find((t) => t.id === id);
          s?.setDocumentName(name);
          setRevision((r) => r + 1);
        }}
        onCommand={executeCommand}
        onSetColorMode={(mode: ColorModeId) => activeSession.setColorMode(mode)}
      />

      {!zenMode && (
        <ToolOptionsBar
          settings={settings}
          state={activeSession.state}
          onUpdateSettings={updateSettings}
          onSetSymmetry={(h, v, d, xa, ya) => activeSession.setSymmetry(h, v, d, xa, ya)}
          onSetTiledMode={(m) => activeSession.setTiledMode(m)}
          onSetGrid={(g) => activeSession.setGrid(g)}
          onSelectAll={() => activeSession.selectAll()}
          onDeselect={() => activeSession.deselect()}
          onInvertSelection={() => activeSession.invertSelection()}
          onModifySelection={(op) => activeSession.modifySelection(op, 1)}
          onCaptureBrush={() => executeCommand('edit.captureBrush')}
          onClearBrush={() => activeSession.clearCustomBrush()}
          onUpdateFloating={(x, y, sx, sy, angle, algo) =>
            activeSession.updateFloatingTransform(x, y, sx, sy, angle, algo)
          }
          onCommitFloating={() => activeSession.commitFloating()}
          onCancelFloating={() => activeSession.cancelFloating()}
        />
      )}

      {/* Main Studio Workspace Row */}
      <div className="flex-1 min-h-0 flex overflow-hidden">
        {!zenMode && (
          <ToolRail
            activeTool={settings.tool}
            primaryColor={settings.primary}
            secondaryColor={settings.secondary}
            onSelectTool={selectTool}
            onSwapColors={swapColors}
          />
        )}

        <CanvasViewport
          session={activeSession}
          revision={revision}
          settings={settings}
          fxPreviewRgba={fxPreviewRgba}
          checkerboard={checkerboard}
          zoom={zoom}
          pan={pan}
          onZoomChange={setZoom}
          onPanChange={setPan}
          onFitRequest={() => fitCanvasInViewport(activeSession)}
          onToggleCheckerboard={() =>
            setCheckerboard((c) => (c === 'dark' ? 'light' : 'dark'))
          }
          onPickColor={(hex, secondary) => {
            if (secondary) {
              updateSettings({ secondary: hex });
            } else {
              updateSettings({ primary: hex });
            }
            if (settings.tool === 'eyedropper') {
              selectTool('pencil');
            }
          }}
        />

        {!zenMode && (
          <aside className="w-64 bg-zinc-950 border-l border-zinc-800/90 flex flex-col overflow-hidden shrink-0 z-20">
            <ColorPalettePanel
              session={activeSession}
              revision={revision}
              settings={settings}
              onUpdateSettings={updateSettings}
              onSwapColors={swapColors}
            />
            <MiniPreviewPanel
              session={activeSession}
              revision={revision}
              settings={settings}
              onUpdateSettings={updateSettings}
            />
          </aside>
        )}
      </div>

      {/* Bottom Animation Timeline Dock */}
      {!zenMode && (
        <TimelineDock
          session={activeSession}
          revision={revision}
          isPlaying={isPlaying}
          onTogglePlay={() => setIsPlaying((p) => !p)}
        />
      )}

      {/* Modals */}
      {activeModal?.kind === 'newSprite' && (
        <NewSpriteModal
          onClose={() => setActiveModal(null)}
          onCreate={(name, w, h, mode, preset) => {
            const newId = `doc-${Date.now()}`;
            const created = SpriteTabSession.createNew(newId, name, w, h, mode, preset);
            setSessions((prev) => {
              const next = [...prev, created];
              void persistSessionNow(
                created,
                next,
                created.id,
                settings.primary,
                settings.secondary,
                checkerboard
              );
              return next;
            });
            setActiveDocId(created.id);
            fitCanvasInViewport(created);
            setActiveModal(null);
          }}
        />
      )}

      {activeModal?.kind === 'resizeSprite' && (
        <ResizeSpriteModal
          session={activeSession}
          onClose={() => {
            setActiveModal(null);
            fitCanvasInViewport(activeSession);
          }}
        />
      )}

      {activeModal?.kind === 'fx' && (
        <AdjustmentsModal
          session={activeSession}
          initialTab={activeModal.tab}
          primaryColor={settings.primary}
          secondaryColor={settings.secondary}
          onPreviewRgba={setFxPreviewRgba}
          onClose={() => {
            setFxPreviewRgba(null);
            setActiveModal(null);
          }}
        />
      )}

      {activeModal?.kind === 'export' && (
        <ExportModal session={activeSession} onClose={() => setActiveModal(null)} />
      )}

      {activeModal?.kind === 'importSheet' && (
        <ImportSpritesheetModal
          onClose={() => setActiveModal(null)}
          onImport={(params) => {
            const newId = `doc-${Date.now()}`;
            const imported = SpriteTabSession.fromSpritesheetPng(
              newId,
              params.name,
              params.pngBytes,
              params.tileW,
              params.tileH,
              params.offsetX,
              params.offsetY,
              params.spacingX,
              params.spacingY,
              params.durationMs,
              params.skipEmpty
            );
            setSessions((prev) => {
              const next = [...prev, imported];
              void persistSessionNow(
                imported,
                next,
                imported.id,
                settings.primary,
                settings.secondary,
                checkerboard
              );
              return next;
            });
            setActiveDocId(imported.id);
            fitCanvasInViewport(imported);
            setActiveModal(null);
            showToast(`Imported ${imported.state.frames.length} frames`);
          }}
        />
      )}

      {activeModal?.kind === 'commandPalette' && (
        <CommandPaletteModal
          onExecute={executeCommand}
          onClose={() => setActiveModal(null)}
        />
      )}

      {activeModal?.kind === 'shortcuts' && (
        <ShortcutsModal onClose={() => setActiveModal(null)} />
      )}

      {/* Subtle Toast Banner */}
      {toastMsg && (
        <div className="fixed bottom-16 left-1/2 -translate-x-1/2 px-3.5 py-1.5 rounded-full bg-zinc-900/95 border border-indigo-500/40 text-xs text-zinc-100 shadow-xl z-50 pointer-events-none">
          {toastMsg}
        </div>
      )}
    </div>
  );
};
