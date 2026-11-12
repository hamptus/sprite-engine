import { type FC, useCallback, useEffect, useLayoutEffect, useMemo, useRef, useState } from 'hono/jsx/dom';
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

const NON_TEXT_INPUT_TYPES = new Set([
  'range',
  'checkbox',
  'radio',
  'color',
  'file',
  'button',
  'submit',
  'reset',
]);

function isTextEditingTarget(target: EventTarget | null): boolean {
  if (!(target instanceof HTMLElement)) {
    return false;
  }
  if (target instanceof HTMLTextAreaElement || target.isContentEditable) {
    return true;
  }
  if (target instanceof HTMLInputElement) {
    return !NON_TEXT_INPUT_TYPES.has(target.type.toLowerCase());
  }
  return false;
}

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

export const App: FC<AppProps> = ({ swReady = false }) => {
  const dbRef = useRef<WorkspaceDatabase | null>(null);
  const fileOpenInputRef = useRef<HTMLInputElement | null>(null);
  const sessionsRef = useRef<SpriteTabSession[]>([]);
  const activeDocIdRef = useRef<string>('');
  const settingsRef = useRef<ToolSettings>(createDefaultToolSettings());
  const checkerboardRef = useRef<'dark' | 'light'>('dark');
  const pendingSaveTimersRef = useRef<Map<string, number>>(new Map());
  const playStepRef = useRef<number>(0);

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

  sessionsRef.current = sessions;
  activeDocIdRef.current = activeDocId;
  settingsRef.current = settings;
  checkerboardRef.current = checkerboard;

  const showToast = useCallback((msg: string) => {
    setToastMsg(msg);
    window.setTimeout(() => {
      setToastMsg((cur) => (cur === msg ? null : cur));
    }, 2400);
  }, []);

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

  const persistPrefsOnly = useCallback(
    async (
      allSessions: SpriteTabSession[],
      currentActiveId: string,
      primary: string,
      secondary: string,
      board: 'dark' | 'light'
    ) => {
      const db = dbRef.current;
      if (!db || allSessions.length === 0) return;
      try {
        await db.saveSessionPrefs({
          openDocIds: allSessions.map((s) => s.id),
          activeDocId: currentActiveId,
          primaryColor: primary,
          secondaryColor: secondary,
          checkerboard: board,
        });
      } catch {
        // Non-fatal in restricted browsing contexts
      }
    },
    []
  );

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
        const savedRev = tabSession.contentRevision;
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
        if (tabSession.contentRevision === savedRev) {
          tabSession.markPersisted();
        }
        await db.saveSessionPrefs({
          openDocIds: allSessions.map((s) => s.id),
          activeDocId: currentActiveId,
          primaryColor: primary,
          secondaryColor: secondary,
          checkerboard: board,
        });
      } catch {
        // Non-fatal in restricted browsing contexts
      }
    },
    []
  );

  // Boot WASM + Restore IndexedDB Workspace
  useEffect(() => {
    let cancelled = false;
    (async () => {
      let openedDb: WorkspaceDatabase | null = null;
      let restoredSessions: SpriteTabSession[] = [];
      try {
        await ensureWasmInitialized();
        if (cancelled) return;

        openedDb = new WorkspaceDatabase();
        dbRef.current = openedDb;

        let initialActiveId = '';

        try {
          const prefs = await openedDb.loadSessionPrefs();
          if (prefs) {
            if (!cancelled) {
              setSettings((prev) => ({
                ...prev,
                primary: prefs.primaryColor || prev.primary,
                secondary: prefs.secondaryColor || prev.secondary,
              }));
              setCheckerboard(prefs.checkerboard || 'dark');
            }

            for (const docId of prefs.openDocIds) {
              const record = await openedDb.getDocument(docId);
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
          for (const s of restoredSessions) {
            s.dispose();
          }
          restoredSessions = [];
        }

        if (cancelled) {
          for (const s of restoredSessions) {
            s.dispose();
          }
          openedDb.close();
          if (dbRef.current === openedDb) {
            dbRef.current = null;
          }
          return;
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

        if (cancelled) {
          for (const s of restoredSessions) {
            s.dispose();
          }
          openedDb.close();
          if (dbRef.current === openedDb) {
            dbRef.current = null;
          }
          return;
        }

        sessionsRef.current = restoredSessions;
        activeDocIdRef.current = initialActiveId;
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
      } catch (err) {
        for (const s of restoredSessions) {
          s.dispose();
        }
        openedDb?.close();
        if (dbRef.current === openedDb) {
          dbRef.current = null;
        }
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

  // Deterministic WASM & IndexedDB resource cleanup on unmount
  useEffect(() => {
    const timersMap = pendingSaveTimersRef.current;
    return () => {
      for (const timer of timersMap.values()) {
        window.clearTimeout(timer);
      }
      timersMap.clear();
      for (const s of sessionsRef.current) {
        s.dispose();
      }
      sessionsRef.current = [];
      dbRef.current?.close();
      dbRef.current = null;
    };
  }, []);

  const activeSession = useMemo(
    () => sessions.find((s) => s.id === activeDocId) ?? sessions[0] ?? null,
    [activeDocId, sessions]
  );

  // Subscribe synchronously to all open WASM sessions; debounce IndexedDB document writes per-tab
  // only when actual content changed (prevents tab-switch data loss, rAF gaps, and playback write storms)
  useLayoutEffect(() => {
    if (sessions.length === 0) return;
    const unsubs = sessions.map((tabSession) =>
      tabSession.subscribe(() => {
        setRevision((r) => r + 1);
        if (!tabSession.hasUnpersistedChanges()) {
          return;
        }
        const prevTimer = pendingSaveTimersRef.current.get(tabSession.id);
        if (prevTimer !== undefined) {
          window.clearTimeout(prevTimer);
        }
        const nextTimer = window.setTimeout(() => {
          pendingSaveTimersRef.current.delete(tabSession.id);
          if (!sessionsRef.current.some((s) => s.id === tabSession.id)) {
            return;
          }
          void persistSessionNow(
            tabSession,
            sessionsRef.current,
            activeDocIdRef.current || tabSession.id,
            settingsRef.current.primary,
            settingsRef.current.secondary,
            checkerboardRef.current
          );
        }, 160);
        pendingSaveTimersRef.current.set(tabSession.id, nextTimer);
      })
    );

    const onVisibilityChange = () => {
      if (document.visibilityState !== 'hidden') return;
      for (const tabSession of sessionsRef.current) {
        const pending = pendingSaveTimersRef.current.get(tabSession.id);
        if (pending !== undefined) {
          window.clearTimeout(pending);
          pendingSaveTimersRef.current.delete(tabSession.id);
        }
        if (tabSession.hasUnpersistedChanges()) {
          void persistSessionNow(
            tabSession,
            sessionsRef.current,
            activeDocIdRef.current || tabSession.id,
            settingsRef.current.primary,
            settingsRef.current.secondary,
            checkerboardRef.current
          );
        }
      }
    };
    document.addEventListener('visibilitychange', onVisibilityChange);

    return () => {
      for (const unsub of unsubs) {
        unsub();
      }
      document.removeEventListener('visibilitychange', onVisibilityChange);
    };
  }, [persistSessionNow, sessions]);

  // Persist lightweight session preferences (colors, checkerboard, active tab) promptly
  useEffect(() => {
    if (!activeSession || sessions.length === 0) return;
    const t = window.setTimeout(() => {
      void persistPrefsOnly(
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
    persistPrefsOnly,
    sessions,
    settings.primary,
    settings.secondary,
  ]);

  // Tag-aware timeline playback loop (supports Forward, Reverse, PingPong without dirtying doc)
  useEffect(() => {
    if (!isPlaying || !activeSession || activeSession.state.frames.length <= 1) {
      return;
    }
    const curFrame = activeSession.state.activeFrame;
    const matchingTag = activeSession.state.tags.find(
      (t) => curFrame >= t.from && curFrame <= t.to
    );
    const seq = activeSession.playbackSequence(matchingTag?.id ?? null);
    if (seq.length <= 1) {
      return;
    }
    if (seq[playStepRef.current] !== curFrame) {
      const foundIdx = seq.indexOf(curFrame);
      playStepRef.current = foundIdx >= 0 ? foundIdx : 0;
    }
    const dur = Math.max(20, activeSession.state.frames[curFrame]?.durationMs ?? 100);
    const id = window.setTimeout(() => {
      const nextStep = (playStepRef.current + 1) % seq.length;
      playStepRef.current = nextStep;
      const nextFrame = seq[nextStep] ?? 0;
      activeSession.setActiveFrame(nextFrame);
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

  // Native change listener on fileOpenInputRef so file selection always triggers cleanly
  useLayoutEffect(() => {
    const el = fileOpenInputRef.current;
    if (!el) return;
    const onFileChange = () => {
      if (el.files && el.files.length > 0) {
        void openFilesIntoTabs(el.files);
        el.value = '';
      }
    };
    el.addEventListener('change', onFileChange);
    return () => el.removeEventListener('change', onFileChange);
  }, [booting, openFilesIntoTabs]);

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

      try {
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
            activeSession.markSaved();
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

          case 'fx.outline':
            setActiveModal({ kind: 'fx', tab: 'outline' });
            break;
          case 'fx.adjustments':
            setActiveModal({ kind: 'fx', tab: 'hsv' });
            break;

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
      } catch (err) {
        showToast(err instanceof Error ? err.message : String(err));
      }
    },
    [activeSession, fitCanvasInViewport, selectTool, showToast, swapColors]
  );

  const activeModalRef = useRef<ActiveModal>(activeModal);
  const activeSessionRef = useRef<SpriteTabSession | null>(activeSession);
  const executeCommandRef = useRef<(commandId: string) => void>(executeCommand);
  activeModalRef.current = activeModal;
  activeSessionRef.current = activeSession;
  executeCommandRef.current = executeCommand;

  // Global keyboard shortcuts attached synchronously once (zero rAF listener detachment window)
  useLayoutEffect(() => {
    const onKeyDown = (e: KeyboardEvent) => {
      const target = e.target as HTMLElement | null;
      const isEditable = isTextEditingTarget(target);
      const currentModal = activeModalRef.current;
      const currentSession = activeSessionRef.current;

      if (e.key === 'Escape') {
        if (currentModal) {
          setFxPreviewRgba(null);
          setActiveModal(null);
          return;
        }
        if (isEditable) {
          target?.blur();
          return;
        }
        if (currentSession?.state.floating) {
          currentSession.cancelFloating();
          return;
        }
      }

      if (isEditable) {
        return;
      }

      const cmd = matchShortcut(e);
      if (!cmd) {
        return;
      }

      if (currentModal !== null && cmd !== 'view.commandPalette') {
        return;
      }

      e.preventDefault();
      executeCommandRef.current(cmd);
    };

    window.addEventListener('keydown', onKeyDown);
    return () => window.removeEventListener('keydown', onKeyDown);
  }, []);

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
    const pendingTimer = pendingSaveTimersRef.current.get(id);
    if (pendingTimer !== undefined) {
      window.clearTimeout(pendingTimer);
      pendingSaveTimersRef.current.delete(id);
    }
    const victim = sessions.find((s) => s.id === id);
    const remaining = sessions.filter((s) => s.id !== id);
    const nextActiveId = activeDocId === id ? remaining[0].id : activeDocId;
    sessionsRef.current = remaining;
    activeDocIdRef.current = nextActiveId;
    setSessions(remaining);
    if (activeDocId === id) {
      setActiveDocId(nextActiveId);
    }
    void persistPrefsOnly(
      remaining,
      nextActiveId,
      settings.primary,
      settings.secondary,
      checkerboard
    );
    if (victim) {
      void dbRef.current?.deleteDocument(id);
      window.setTimeout(() => {
        victim.dispose();
      }, 0);
    }
  };

  return (
    <div
      data-testid="spritestudio-app"
      data-sw-ready={swReady ? 'true' : 'false'}
      className="h-screen w-screen bg-zinc-950 text-zinc-100 flex flex-col overflow-hidden"
    >
      <input
        ref={fileOpenInputRef}
        type="file"
        multiple
        data-testid="open-file-input"
        accept=".ase,.aseprite,.png,.gif,.spritestudio"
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
        onSetColorMode={(mode: ColorModeId) => {
          try {
            activeSession.setColorMode(mode);
          } catch (err) {
            showToast(err instanceof Error ? err.message : String(err));
          }
        }}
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
          onDeselect={() => {
            try {
              activeSession.deselect();
            } catch (err) {
              showToast(err instanceof Error ? err.message : String(err));
            }
          }}
          onInvertSelection={() => activeSession.invertSelection()}
          onModifySelection={(op) => activeSession.modifySelection(op, 1)}
          onCaptureBrush={() => executeCommand('edit.captureBrush')}
          onClearBrush={() => activeSession.clearCustomBrush()}
          onUpdateFloating={(x, y, sx, sy, angle, algo) => {
            try {
              activeSession.updateFloatingTransform(x, y, sx, sy, angle, algo);
            } catch (err) {
              showToast(err instanceof Error ? err.message : String(err));
            }
          }}
          onCommitFloating={() => {
            try {
              activeSession.commitFloating();
            } catch (err) {
              showToast(err instanceof Error ? err.message : String(err));
            }
          }}
          onCancelFloating={() => activeSession.cancelFloating()}
        />
      )}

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
          onNotify={showToast}
        />

        {!zenMode && (
          <aside className="w-64 bg-zinc-950 border-l border-zinc-800/90 flex flex-col overflow-hidden shrink-0 z-20">
            <ColorPalettePanel
              session={activeSession}
              revision={revision}
              settings={settings}
              onUpdateSettings={updateSettings}
              onSwapColors={swapColors}
              onNotify={showToast}
            />
            <MiniPreviewPanel
              session={activeSession}
              revision={revision}
              settings={settings}
              onUpdateSettings={updateSettings}
              onNotify={showToast}
            />
          </aside>
        )}
      </div>

      {!zenMode && (
        <TimelineDock
          session={activeSession}
          revision={revision}
          isPlaying={isPlaying}
          onTogglePlay={() => setIsPlaying((p) => !p)}
          onNotify={showToast}
        />
      )}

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

      {toastMsg && (
        <div className="fixed bottom-16 left-1/2 -translate-x-1/2 px-3.5 py-1.5 rounded-full bg-zinc-900/95 border border-indigo-500/40 text-xs text-zinc-100 shadow-xl z-50 pointer-events-none">
          {toastMsg}
        </div>
      )}
    </div>
  );
};
