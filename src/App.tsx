import React, { useCallback, useEffect, useMemo, useRef, useState } from 'react';
import { listen } from '@tauri-apps/api/event';
import {
  AlertCircle,
  Check,
  Copy,
  Edit3,
  FileOutput,
  FolderArchive,
  Loader2,
  RotateCcw,
  Scissors,
  Smartphone,
  Trash2,
  X,
} from 'lucide-react';
import type {
  ContextMenuState,
  DriveInfo,
  FileCategory,
  FileEntry,
  GroupBy,
  NavDirection,
  QuickAccessItem,
  SortDir,
  SortField,
  TabState,
  ViewMode,
} from './types';
import { api } from './api';
import { getParentPath, isConvertibleDocument, sortEntries } from './utils/format';
import {
  createTab,
  isVirtualPath,
  resolveFolderPrefs,
  useWorkspaceSettings,
} from './hooks/useWorkspaceSettings';
import { usePhoneBridge } from './hooks/usePhoneBridge';
import { useFileOperations } from './hooks/useFileOperations';
import { useGlobalShortcuts } from './hooks/useGlobalShortcuts';
import { TitleBar } from './components/TitleBar';
import { Sidebar } from './components/Sidebar';
import { Toolbar } from './components/Toolbar';
import { CommandBar } from './components/CommandBar';
import { CategoryBar } from './components/CategoryBar';
import { FilePane } from './components/FilePane';
import { SpecialViews } from './components/SpecialViews';
import { RecycleBinView } from './components/RecycleBinView';
import { PreviewPane } from './components/PreviewPane';
import { QuickLookModal } from './components/QuickLookModal';
import { TidyModal } from './components/TidyModal';
import { BatchRenameModal } from './components/BatchRenameModal';
import { ConvertModal } from './components/ConvertModal';
import { CommandPalette } from './components/CommandPalette';
import { ContextMenu } from './components/ContextMenu';
import { StatusBar } from './components/StatusBar';
import { SettingsPopover } from './components/SettingsPopover';
import { PhoneHomeView, PhonePairingModal } from './components/PhoneView';
import { PhonePhotosView } from './components/PhonePhotosView';

export const App: React.FC = () => {
  const [quickAccess, setQuickAccess] = useState<QuickAccessItem[]>([]);
  const [drives, setDrives] = useState<DriveInfo[]>([]);
  const [appReady, setAppReady] = useState(false);

  const [tabs, setTabs] = useState<TabState[]>(() => [createTab('')]);
  const [activeTabId, setActiveTabId] = useState<string>(() => tabs[0].id);
  const [secondaryTab, setSecondaryTab] = useState<TabState>(() => createTab(''));
  const [splitPane, setSplitPane] = useState(false);
  const [activePane, setActivePane] = useState<'primary' | 'secondary'>('primary');
  const [previewPane, setPreviewPane] = useState(false);
  const [showHidden, setShowHidden] = useState(false);

  const [primaryEntries, setPrimaryEntries] = useState<FileEntry[]>([]);
  const [primaryLoading, setPrimaryLoading] = useState(false);
  const [primaryError, setPrimaryError] = useState<string | null>(null);
  const [primarySelected, setPrimarySelected] = useState<Set<string>>(new Set());

  const [secondaryEntries, setSecondaryEntries] = useState<FileEntry[]>([]);
  const [secondaryLoading, setSecondaryLoading] = useState(false);
  const [secondaryError, setSecondaryError] = useState<string | null>(null);
  const [secondarySelected, setSecondarySelected] = useState<Set<string>>(new Set());

  // Instant in-memory directory cache for 0ms Back/Forward/revisit
  const dirCacheRef = useRef<Map<string, FileEntry[]>>(new Map());
  const pendingFsRefreshRef = useRef(false);

  // Render-synced animation state: only bumps when the new folder's entries are actually ready (ZERO 1st-visit flicker!)
  const [primaryAnim, setPrimaryAnim] = useState<{ dir: NavDirection; key: number }>({
    dir: 'jump',
    key: 0,
  });
  const [secondaryAnim, setSecondaryAnim] = useState<{ dir: NavDirection; key: number }>({
    dir: 'jump',
    key: 0,
  });
  const lastRenderedPathRef = useRef<{ primary: string; secondary: string }>({
    primary: '',
    secondary: '',
  });
  const loadSeqRef = useRef<{ primary: number; secondary: number }>({
    primary: 0,
    secondary: 0,
  });

  const [batchRenameOpen, setBatchRenameOpen] = useState(false);
  const [convertOpen, setConvertOpen] = useState(false);
  const [recycleRefreshKey, setRecycleRefreshKey] = useState(0);
  const [recycleStats, setRecycleStats] = useState({
    total: 0,
    visible: 0,
    selected: 0,
    selectedSize: 0,
  });

  const [searching, setSearching] = useState(false);
  const [contextMenu, setContextMenu] = useState<ContextMenuState | null>(null);
  const [quickLookEntry, setQuickLookEntry] = useState<FileEntry | null>(null);
  const [tidyOpen, setTidyOpen] = useState(false);
  const [paletteOpen, setPaletteOpen] = useState(false);
  const [toast, setToast] = useState<{
    msg: string;
    kind: 'info' | 'loading' | 'error';
    actionLabel?: string;
    onAction?: () => void;
    seq: number;
  } | null>(null);
  const [pathInputTrigger, setPathInputTrigger] = useState(0);

  const searchInputRef = useRef<HTMLInputElement>(null);
  const toastTimerRef = useRef<number | null>(null);

  const showToast = useCallback(
    (
      msg: string,
      opts?: { actionLabel?: string; onAction?: () => void; durationMs?: number }
    ) => {
      const lower = msg.toLowerCase();
      const isLoading = msg.endsWith('...') || msg.endsWith('…');
      const isError =
        lower.startsWith('error') ||
        lower.includes('failed') ||
        lower.includes('cannot ') ||
        lower.includes('unreachable');
      const kind: 'info' | 'loading' | 'error' = isLoading
        ? 'loading'
        : isError
        ? 'error'
        : 'info';
      setToast({
        msg,
        kind,
        actionLabel: opts?.actionLabel,
        onAction: opts?.onAction,
        seq: Date.now(),
      });
      if (toastTimerRef.current) window.clearTimeout(toastTimerRef.current);
      const dur = opts?.durationMs ?? (opts?.actionLabel ? 4600 : isLoading ? 8000 : 2800);
      toastTimerRef.current = window.setTimeout(() => setToast(null), dur);
    },
    []
  );

  const {
    folderPrefsRef,
    saveFolderPref,
    pinnedPaths,
    windowEffect,
    fileTags,
    recentPaths,
    recordRecentPath,
    userSettings,
    settingsOpen,
    setSettingsOpen,
    isTouchActive,
    handlePinToggle,
    handlePinAdd,
    handleMovePin,
    handleSetTag,
    handleSelectEffect,
    handleUpdateSettings,
    handleToggleUiStyle,
    handleToggleTouchMode,
    handleCycleEffect,
  } = useWorkspaceSettings(showToast);

  const primaryTab = useMemo(
    () => tabs.find((t) => t.id === activeTabId) || tabs[0],
    [tabs, activeTabId]
  );

  const currentTab = activePane === 'primary' ? primaryTab : secondaryTab;

  const updateTab = useCallback(
    (pane: 'primary' | 'secondary', updater: (t: TabState) => TabState) => {
      if (pane === 'primary') {
        setTabs((prev) => prev.map((t) => (t.id === activeTabId ? updater(t) : t)));
      } else {
        setSecondaryTab((prev) => updater(prev));
      }
    },
    [activeTabId]
  );

  // Initial load: quick access, drives, startup CLI path (or Downloads)
  useEffect(() => {
    api.setWindowEffect(windowEffect).catch(() => {});
    Promise.all([api.getQuickAccess(), api.getDrives(), api.getStartupPath().catch(() => null)])
      .then(([qa, dr, startupPath]) => {
        setQuickAccess(qa);
        setDrives(dr);
        const downloads = qa.find((q) => q.name === 'Downloads');
        const desktop = qa.find((q) => q.name === 'Desktop');
        const startPath = startupPath || downloads?.path || desktop?.path || 'velo://home';
        const secondPath = desktop?.path || 'velo://this-pc';
        const firstTab = createTab(startPath);
        setTabs([firstTab]);
        setActiveTabId(firstTab.id);
        setSecondaryTab(createTab(secondPath));
        requestAnimationFrame(() => setAppReady(true));
      })
      .catch(() => {
        const fallback = createTab('C:\\');
        setTabs([fallback]);
        setActiveTabId(fallback.id);
        setSecondaryTab(createTab('C:\\'));
        setAppReady(true);
      });
  }, []);

  // Single-instance listener: opening a folder from Windows opens it as a new tab (or focuses existing tab)
  useEffect(() => {
    const unlisten = listen<string>('open-path', (event) => {
      const incoming = event.payload;
      if (!incoming) return;
      setTabs((prev) => {
        const existing = prev.find((t) => t.path.toLowerCase() === incoming.toLowerCase());
        if (existing) {
          setActiveTabId(existing.id);
          setActivePane('primary');
          return prev;
        }
        const nt = createTab(incoming);
        setActiveTabId(nt.id);
        setActivePane('primary');
        return [...prev, nt];
      });
    });
    return () => {
      unlisten.then((fn) => fn()).catch(() => {});
    };
  }, []);

  // Load directory or recursive search for a pane
  const loadPane = useCallback(
    async (pane: 'primary' | 'secondary', tab: TabState, hidden: boolean) => {
      if (!tab.path) return;
      const setEntries = pane === 'primary' ? setPrimaryEntries : setSecondaryEntries;
      const setLoading = pane === 'primary' ? setPrimaryLoading : setSecondaryLoading;
      const setError = pane === 'primary' ? setPrimaryError : setSecondaryError;
      const setAnim = pane === 'primary' ? setPrimaryAnim : setSecondaryAnim;

      const seq = ++loadSeqRef.current[pane];
      const pathChanged =
        lastRenderedPathRef.current[pane].toLowerCase() !== tab.path.toLowerCase();

      const commitAnimIfPathChanged = () => {
        if (pathChanged) {
          lastRenderedPathRef.current[pane] = tab.path;
          setAnim((prev) => ({ dir: tab.navDirection, key: prev.key + 1 }));
        }
      };

      if (isVirtualPath(tab.path)) {
        setEntries([]);
        setLoading(false);
        setError(null);
        commitAnimIfPathChanged();
        return;
      }

      if (tab.recursiveSearch && tab.filter.trim().length > 0) {
        setLoading(true);
        setSearching(true);
        setError(null);
        try {
          const res = await api.searchRecursive(tab.path, tab.filter.trim(), 300);
          if (loadSeqRef.current[pane] !== seq) return;
          setEntries(res);
        } catch (e) {
          if (loadSeqRef.current[pane] !== seq) return;
          setError(String(e));
        } finally {
          if (loadSeqRef.current[pane] === seq) {
            setLoading(false);
            setSearching(false);
          }
        }
        return;
      }

      const cacheKey = `${tab.path.toLowerCase()}|${hidden ? '1' : '0'}`;
      const cached = dirCacheRef.current.get(cacheKey);
      if (cached) {
        setEntries(cached);
        setLoading(false);
        commitAnimIfPathChanged();
      } else {
        // Keep current folder visible for the few milliseconds Rust reads the new folder,
        // then swap entries + trigger glide animation together in one atomic render (zero flicker!)
        setLoading(true);
      }
      setError(null);
      try {
        const res = await api.listDirectory(tab.path, hidden);
        if (loadSeqRef.current[pane] !== seq) return;
        dirCacheRef.current.set(cacheKey, res);
        setEntries(res);
        if (!cached) {
          commitAnimIfPathChanged();
        }
      } catch (e) {
        if (loadSeqRef.current[pane] !== seq) return;
        setError(String(e));
        if (!cached) {
          setEntries([]);
          commitAnimIfPathChanged();
        }
      } finally {
        if (loadSeqRef.current[pane] === seq) {
          setLoading(false);
        }
      }
    },
    []
  );

  // Trigger primary pane load
  useEffect(() => {
    const delay = primaryTab.recursiveSearch && primaryTab.filter ? 220 : 0;
    const timer = window.setTimeout(() => {
      loadPane('primary', primaryTab, showHidden);
    }, delay);
    return () => window.clearTimeout(timer);
  }, [
    primaryTab.path,
    primaryTab.recursiveSearch,
    primaryTab.recursiveSearch ? primaryTab.filter : '',
    showHidden,
    loadPane,
  ]);

  // Trigger secondary pane load
  useEffect(() => {
    if (!splitPane) return;
    const delay = secondaryTab.recursiveSearch && secondaryTab.filter ? 220 : 0;
    const timer = window.setTimeout(() => {
      loadPane('secondary', secondaryTab, showHidden);
    }, delay);
    return () => window.clearTimeout(timer);
  }, [
    splitPane,
    secondaryTab.path,
    secondaryTab.recursiveSearch,
    secondaryTab.recursiveSearch ? secondaryTab.filter : '',
    showHidden,
    loadPane,
  ]);

  // Track recent real folders
  useEffect(() => {
    recordRecentPath(currentTab.path);
  }, [currentTab.path, recordRecentPath]);

  // Watch active folder for live filesystem updates (stop watching on virtual/phone paths)
  useEffect(() => {
    if (
      currentTab.path &&
      !isVirtualPath(currentTab.path) &&
      !currentTab.path.startsWith('phone://')
    ) {
      api.watchDirectory(currentTab.path).catch(() => {});
    } else {
      api.watchDirectory('').catch(() => {});
    }
  }, [currentTab.path]);

  const latestPaneStateRef = useRef({
    primaryTab,
    secondaryTab,
    splitPane,
    showHidden,
    loadPane,
  });
  latestPaneStateRef.current = {
    primaryTab,
    secondaryTab,
    splitPane,
    showHidden,
    loadPane,
  };

  useEffect(() => {
    const unlisten = listen<string>('fs-changed', (event) => {
      if (document.hidden) {
        pendingFsRefreshRef.current = true;
        return;
      }
      const changedPath = event.payload;
      if (changedPath === primaryTab.path && !primaryTab.recursiveSearch) {
        loadPane('primary', primaryTab, showHidden);
      }
      if (splitPane && changedPath === secondaryTab.path && !secondaryTab.recursiveSearch) {
        loadPane('secondary', secondaryTab, showHidden);
      }
    });
    return () => {
      unlisten.then((fn) => fn()).catch(() => {});
    };
  }, [primaryTab, secondaryTab, splitPane, showHidden, loadPane]);

  const handleForegroundResume = useCallback(() => {
    if (!pendingFsRefreshRef.current) return;
    pendingFsRefreshRef.current = false;
    const {
      primaryTab: pTab,
      secondaryTab: sTab,
      splitPane: isSplit,
      showHidden: sHidden,
      loadPane: reload,
    } = latestPaneStateRef.current;
    if (
      pTab.path &&
      !isVirtualPath(pTab.path) &&
      !pTab.path.startsWith('phone://') &&
      !pTab.recursiveSearch
    ) {
      reload('primary', pTab, sHidden);
    }
    if (
      isSplit &&
      sTab.path &&
      !isVirtualPath(sTab.path) &&
      !sTab.path.startsWith('phone://') &&
      !sTab.recursiveSearch
    ) {
      reload('secondary', sTab, sHidden);
    }
  }, []);

  const {
    phoneStatus,
    setPhoneStatus,
    phonePairingOpen,
    setPhonePairingOpen,
    receivedTransfer,
    setReceivedTransfer,
  } = usePhoneBridge(showToast, handleForegroundResume);

  const refreshActive = useCallback(() => {
    loadPane('primary', primaryTab, showHidden);
    if (splitPane) loadPane('secondary', secondaryTab, showHidden);
    setRecycleRefreshKey((k) => k + 1);
    api.getDrives().then(setDrives).catch(() => {});
    api.getPhoneStatus(true).then(setPhoneStatus).catch(() => {});
  }, [primaryTab, secondaryTab, splitPane, showHidden, loadPane]);

  const navigateTo = useCallback(
    (
      destPath: string,
      pane: 'primary' | 'secondary' = activePane,
      direction: NavDirection = 'jump'
    ) => {
      const prefs = resolveFolderPrefs(destPath, folderPrefsRef.current);
      updateTab(pane, (t) => {
        if (t.path.toLowerCase() === destPath.toLowerCase()) return t;
        const sliced = t.history.slice(0, t.historyIndex + 1);
        sliced.push(destPath);
        return {
          ...t,
          path: destPath,
          history: sliced,
          historyIndex: sliced.length - 1,
          navDirection: direction,
          navVersion: t.navVersion + 1,
          filter: '',
          categoryFilter: 'all',
          recursiveSearch: false,
          viewMode: prefs.viewMode,
          sortField: prefs.sortField,
          sortDir: prefs.sortDir,
          groupBy: prefs.groupBy,
        };
      });
      if (pane === 'primary') setPrimarySelected(new Set());
      else setSecondarySelected(new Set());
    },
    [activePane, updateTab]
  );

  const goBack = useCallback(
    (pane: 'primary' | 'secondary' = activePane) => {
      updateTab(pane, (t) => {
        if (t.historyIndex <= 0) return t;
        const nextIdx = t.historyIndex - 1;
        const targetPath = t.history[nextIdx];
        const prefs = resolveFolderPrefs(targetPath, folderPrefsRef.current);
        return {
          ...t,
          path: targetPath,
          historyIndex: nextIdx,
          navDirection: 'out',
          navVersion: t.navVersion + 1,
          filter: '',
          categoryFilter: 'all',
          recursiveSearch: false,
          viewMode: prefs.viewMode,
          sortField: prefs.sortField,
          sortDir: prefs.sortDir,
          groupBy: prefs.groupBy,
        };
      });
      if (pane === 'primary') setPrimarySelected(new Set());
      else setSecondarySelected(new Set());
    },
    [activePane, updateTab]
  );

  const goForward = useCallback(
    (pane: 'primary' | 'secondary' = activePane) => {
      updateTab(pane, (t) => {
        if (t.historyIndex >= t.history.length - 1) return t;
        const nextIdx = t.historyIndex + 1;
        const targetPath = t.history[nextIdx];
        const prefs = resolveFolderPrefs(targetPath, folderPrefsRef.current);
        return {
          ...t,
          path: targetPath,
          historyIndex: nextIdx,
          navDirection: 'in',
          navVersion: t.navVersion + 1,
          filter: '',
          categoryFilter: 'all',
          recursiveSearch: false,
          viewMode: prefs.viewMode,
          sortField: prefs.sortField,
          sortDir: prefs.sortDir,
          groupBy: prefs.groupBy,
        };
      });
      if (pane === 'primary') setPrimarySelected(new Set());
      else setSecondarySelected(new Set());
    },
    [activePane, updateTab]
  );

  const goUp = useCallback(
    (pane: 'primary' | 'secondary' = activePane) => {
      const targetTab = pane === 'primary' ? primaryTab : secondaryTab;
      const parent = getParentPath(targetTab.path);
      if (parent) navigateTo(parent, pane, 'out');
    },
    [activePane, primaryTab, secondaryTab, navigateTo]
  );

  const handleDoubleClickEmpty = useCallback(
    (pane: 'primary' | 'secondary') => {
      if (!userSettings.doubleClickEmptyGoesBack) return;
      const targetTab = pane === 'primary' ? primaryTab : secondaryTab;
      if (targetTab.historyIndex > 0) {
        goBack(pane);
      } else {
        goUp(pane);
      }
    },
    [userSettings.doubleClickEmptyGoesBack, primaryTab, secondaryTab, goBack, goUp]
  );

  // Filter & sort entries
  const filterAndSort = useCallback(
    (entries: FileEntry[], tab: TabState) => {
      let list = entries;
      if (tab.categoryFilter !== 'all') {
        list = list.filter((e) => e.category === tab.categoryFilter);
      }
      if (!tab.recursiveSearch && tab.filter.trim()) {
        const q = tab.filter.trim().toLowerCase();
        list = list.filter((e) => e.name.toLowerCase().includes(q));
      }
      return sortEntries(list, tab.sortField, tab.sortDir);
    },
    []
  );

  const visiblePrimary = useMemo(
    () => filterAndSort(primaryEntries, primaryTab),
    [primaryEntries, primaryTab, filterAndSort]
  );

  const visibleSecondary = useMemo(
    () => filterAndSort(secondaryEntries, secondaryTab),
    [secondaryEntries, secondaryTab, filterAndSort]
  );

  const activeEntries = activePane === 'primary' ? primaryEntries : secondaryEntries;
  const activeVisible = activePane === 'primary' ? visiblePrimary : visibleSecondary;
  const activeSelected = activePane === 'primary' ? primarySelected : secondarySelected;
  const setActiveSelected = activePane === 'primary' ? setPrimarySelected : setSecondarySelected;

  const selectedEntryObjects = useMemo(() => {
    return activeVisible.filter((e) => activeSelected.has(e.path));
  }, [activeVisible, activeSelected]);

  const convertibleSelectedEntries = useMemo(() => {
    return selectedEntryObjects.filter((e) => !e.isDir && isConvertibleDocument(e.extension));
  }, [selectedEntryObjects]);

  const primarySelectedEntry = selectedEntryObjects[0] || null;
  const selectedTotalSize = useMemo(
    () => selectedEntryObjects.reduce((acc, e) => acc + (e.isDir ? 0 : e.size), 0),
    [selectedEntryObjects]
  );

  const {
    folderSizes,
    clipboard,
    renamingPath,
    setRenamingPath,
    lastTidyUndo,
    handleOpenEntry,
    handleCreateFolder,
    handleCreateTextFile,
    handleRenameCommit,
    handleBatchRenameApply,
    handleDuplicate,
    handleCompressZip,
    handleCalcFolderSize,
    handleUndo,
    handleCopy,
    handleCut,
    handlePaste,
    handleDelete,
    handleDropFilesToTrash,
    handleConvertComplete,
    handleDropEntries,
    handleExecuteTidy,
    handleUndoTidy,
    handleExtractZip,
    handleInvertSelection,
    handleProperties,
  } = useFileOperations({
    currentTab,
    activePane,
    showHidden,
    activeVisible,
    activeSelected,
    selectedEntryObjects,
    setActiveSelected,
    loadPane,
    refreshActive,
    navigateTo,
    showToast,
  });

  const cutPathsSet = useMemo(
    () => new Set(clipboard?.mode === 'cut' ? clipboard.paths : []),
    [clipboard]
  );

  const handleRecycleCountChange = useCallback(
    (total: number, visible: number, selected: number, selectedSize: number) => {
      setRecycleStats({ total, visible, selected, selectedSize });
    },
    []
  );

  const handleNewTab = useCallback(() => {
    const nt = createTab(primaryTab.path);
    setTabs((prev) => [...prev, nt]);
    setActiveTabId(nt.id);
    setActivePane('primary');
  }, [primaryTab.path]);

  const handleCloseTab = useCallback(
    (id: string) => {
      setTabs((prev) => {
        if (prev.length <= 1) return prev;
        const idx = prev.findIndex((t) => t.id === id);
        const next = prev.filter((t) => t.id !== id);
        if (id === activeTabId) {
          const fallback = next[Math.max(0, idx - 1)] || next[0];
          setActiveTabId(fallback.id);
        }
        return next;
      });
    },
    [activeTabId]
  );

  const handleSortChange = useCallback(
    (pane: 'primary' | 'secondary', field: SortField) => {
      updateTab(pane, (t) => {
        const nextDir: SortDir =
          t.sortField === field ? (t.sortDir === 'asc' ? 'desc' : 'asc') : 'asc';
        saveFolderPref(t.path, { sortField: field, sortDir: nextDir });
        return {
          ...t,
          sortField: field,
          sortDir: nextDir,
        };
      });
    },
    [updateTab, saveFolderPref]
  );

  const stepQuickLook = useCallback(
    (delta: number) => {
      if (!quickLookEntry || activeVisible.length === 0) return;
      const idx = activeVisible.findIndex((e) => e.path === quickLookEntry.path);
      if (idx === -1) return;
      const nextIdx = (idx + delta + activeVisible.length) % activeVisible.length;
      const nextEntry = activeVisible[nextIdx];
      setQuickLookEntry(nextEntry);
      setActiveSelected(new Set([nextEntry.path]));
    },
    [quickLookEntry, activeVisible, setActiveSelected]
  );

  useGlobalShortcuts({
    quickLookEntry,
    setQuickLookEntry,
    stepQuickLook,
    handleOpenEntry,
    activePane,
    updateTab,
    searchInputRef,
    setPaletteOpen,
    setPathInputTrigger,
    handleNewTab,
    handleCloseTab,
    activeTabId,
    setSplitPane,
    setPreviewPane,
    setShowHidden,
    handleCreateFolder,
    goBack,
    goForward,
    goUp,
    refreshActive,
    paletteOpen,
    tidyOpen,
    convertOpen,
    primarySelectedEntry,
    activeSelected,
    setActiveSelected,
    setBatchRenameOpen,
    setRenamingPath,
    handleProperties,
    handleDuplicate,
    handleUndo,
    handleDelete,
    activeVisible,
    handleCopy,
    handleCut,
    handlePaste,
  });

  const ctxTargetPath = contextMenu?.entry?.path || currentTab.path;
  const ctxIsPinned = pinnedPaths.some((p) => p.toLowerCase() === ctxTargetPath.toLowerCase());

  const pinnedSet = useMemo(
    () => new Set(pinnedPaths.map((p) => p.toLowerCase())),
    [pinnedPaths]
  );
  const isCurrentPinned = Boolean(
    currentTab.path && !isVirtualPath(currentTab.path) && pinnedSet.has(currentTab.path.toLowerCase())
  );
  const quickLookIndex = useMemo(() => {
    if (!quickLookEntry) return -1;
    return activeVisible.findIndex((e) => e.path === quickLookEntry.path);
  }, [quickLookEntry, activeVisible]);
  const quickLookPrevEntry = useMemo(() => {
    if (quickLookIndex < 0 || activeVisible.length <= 1) return null;
    return activeVisible[(quickLookIndex - 1 + activeVisible.length) % activeVisible.length];
  }, [quickLookIndex, activeVisible]);
  const quickLookNextEntry = useMemo(() => {
    if (quickLookIndex < 0 || activeVisible.length <= 1) return null;
    return activeVisible[(quickLookIndex + 1) % activeVisible.length];
  }, [quickLookIndex, activeVisible]);
  const primaryFilterKey = primaryTab.categoryFilter;
  const secondaryFilterKey = secondaryTab.categoryFilter;

  const renderPrimaryContent = () => {
    if (primaryTab.path === 'velo://home') {
      return (
        <SpecialViews
          mode="home"
          uiStyle={userSettings.uiStyle}
          quickAccess={quickAccess}
          pinnedPaths={pinnedPaths}
          drives={drives}
          navDirection={primaryAnim.dir}
          navKey={primaryAnim.key}
          onNavigate={(p, dir) => navigateTo(p, 'primary', dir || 'in')}
          onQuickLook={setQuickLookEntry}
          onOpenExternal={(e) => handleOpenEntry(e, 'primary')}
        />
      );
    }
    if (primaryTab.path === 'velo://this-pc') {
      return (
        <SpecialViews
          mode="this-pc"
          uiStyle={userSettings.uiStyle}
          quickAccess={quickAccess}
          pinnedPaths={pinnedPaths}
          drives={drives}
          navDirection={primaryAnim.dir}
          navKey={primaryAnim.key}
          onNavigate={(p, dir) => navigateTo(p, 'primary', dir || 'in')}
          onQuickLook={setQuickLookEntry}
          onOpenExternal={(e) => handleOpenEntry(e, 'primary')}
        />
      );
    }
    if (primaryTab.path === 'velo://gallery') {
      return (
        <SpecialViews
          mode="gallery"
          uiStyle={userSettings.uiStyle}
          quickAccess={quickAccess}
          pinnedPaths={pinnedPaths}
          drives={drives}
          navDirection={primaryAnim.dir}
          navKey={primaryAnim.key}
          onNavigate={(p, dir) => navigateTo(p, 'primary', dir || 'in')}
          onQuickLook={setQuickLookEntry}
          onOpenExternal={(e) => handleOpenEntry(e, 'primary')}
        />
      );
    }
    if (primaryTab.path === 'velo://recycle-bin') {
      return (
        <RecycleBinView
          filter={primaryTab.filter}
          navDirection={primaryAnim.dir}
          navKey={primaryAnim.key}
          refreshTrigger={recycleRefreshKey}
          onToast={showToast}
          onCountChange={handleRecycleCountChange}
        />
      );
    }
    if (primaryTab.path === 'phone://home') {
      return (
        <PhoneHomeView
          status={phoneStatus}
          navDirection={primaryAnim.dir}
          navKey={primaryAnim.key}
          onNavigate={(p, dir) => navigateTo(p, 'primary', dir || 'in')}
          onQuickLook={setQuickLookEntry}
          onOpenExternal={(e) => handleOpenEntry(e, 'primary')}
          onOpenPairingModal={() => setPhonePairingOpen(true)}
          onStatusChange={setPhoneStatus}
          onToast={showToast}
        />
      );
    }
    if (primaryTab.path === 'phone://photos') {
      return (
        <PhonePhotosView
          entries={visiblePrimary}
          loading={primaryLoading}
          status={phoneStatus}
          selectedPaths={primarySelected}
          navDirection={primaryAnim.dir}
          navKey={primaryAnim.key}
          isTouchActive={isTouchActive}
          onSelect={(sel) => setPrimarySelected(sel)}
          onQuickLook={setQuickLookEntry}
          onOpenExternal={(e) => handleOpenEntry(e, 'primary')}
          onSaveToPc={async (items) => {
            const downloads = quickAccess.find((q) => q.name === 'Downloads')?.path;
            if (!downloads) {
              showToast('Could not locate PC Downloads folder');
              return;
            }
            try {
              showToast(`Copying ${items.length} item${items.length === 1 ? '' : 's'} to Downloads...`);
              await api.copyEntries(items.map((x) => x.path), downloads);
              showToast(`Saved ${items.length} item${items.length === 1 ? '' : 's'} to PC Downloads`);
            } catch (e) {
              showToast(String(e));
            }
          }}
          onSyncNow={async () => {
            try {
              const next = await api.syncPhoneNow();
              setPhoneStatus(next);
              refreshActive();
            } catch (e) {
              showToast(String(e));
            }
          }}
        />
      );
    }
    return (
      <FilePane
        paneId="primary"
        isActivePane={activePane === 'primary'}
        path={primaryTab.path}
        entries={visiblePrimary}
        loading={primaryLoading}
        error={primaryError}
        viewMode={primaryTab.viewMode}
        sortField={primaryTab.sortField}
        sortDir={primaryTab.sortDir}
        groupBy={primaryTab.groupBy}
        selectedPaths={primarySelected}
        cutPaths={cutPathsSet}
        renamingPath={activePane === 'primary' ? renamingPath : null}
        pinnedSet={pinnedSet}
        fileTags={fileTags}
        showExtensions={userSettings.showExtensions}
        showHoverActions={userSettings.showHoverActions}
        filterKey={primaryFilterKey}
        onActivatePane={() => setActivePane('primary')}
        onSelect={(sel) => setPrimarySelected(sel)}
        onOpenEntry={(entry) => handleOpenEntry(entry, 'primary')}
        onSortChange={(f) => handleSortChange('primary', f)}
        onContextMenu={(e, entry) =>
          setContextMenu({ x: e.clientX, y: e.clientY, entry, paneId: 'primary' })
        }
        onStartRename={(p) => setRenamingPath(p)}
        onRenameCommit={handleRenameCommit}
        onRenameCancel={() => setRenamingPath(null)}
        onDropEntries={handleDropEntries}
        onQuickLook={setQuickLookEntry}
        onPinToggle={handlePinToggle}
        onDoubleClickEmpty={() => handleDoubleClickEmpty('primary')}
        navDirection={primaryAnim.dir}
        navKey={primaryAnim.key}
        folderSizes={folderSizes}
        isTouchActive={isTouchActive}
      />
    );
  };

  return (
    <div
      className={`app-shell style-${userSettings.uiStyle} effect-${windowEffect} ${
        isTouchActive ? 'touch-mode' : ''
      } ${appReady ? 'app-ready' : 'app-booting'}`}
      style={
        windowEffect !== 'solid'
          ? ({ '--glass-alpha': String(userSettings.glassOpacity) } as React.CSSProperties)
          : undefined
      }
    >
      <TitleBar
        tabs={tabs}
        activeTabId={activeTabId}
        onSelectTab={(id) => {
          setActiveTabId(id);
          setActivePane('primary');
        }}
        onNewTab={handleNewTab}
        onCloseTab={handleCloseTab}
      />

      <Toolbar
        uiStyle={userSettings.uiStyle}
        path={currentTab.path}
        canBack={currentTab.historyIndex > 0}
        canForward={currentTab.historyIndex < currentTab.history.length - 1}
        canUp={getParentPath(currentTab.path) !== null}
        isCurrentPinned={isCurrentPinned}
        onBack={() => goBack(activePane)}
        onForward={() => goForward(activePane)}
        onUp={() => goUp(activePane)}
        onNavigate={(p) => navigateTo(p, activePane, 'jump')}
        onRefresh={refreshActive}
        onTogglePinCurrent={() => handlePinToggle(currentTab.path)}
        filter={currentTab.filter}
        onFilterChange={(val) => updateTab(activePane, (t) => ({ ...t, filter: val }))}
        recursiveSearch={currentTab.recursiveSearch}
        onToggleRecursiveSearch={() =>
          updateTab(activePane, (t) => ({ ...t, recursiveSearch: !t.recursiveSearch }))
        }
        searching={searching}
        searchInputRef={searchInputRef}
        pathInputTrigger={pathInputTrigger}
      />

      <CommandBar
        uiStyle={userSettings.uiStyle}
        hasSelection={activeSelected.size > 0}
        singleSelection={activeSelected.size === 1}
        convertibleCount={convertibleSelectedEntries.length}
        canPaste={Boolean(clipboard && clipboard.paths.length > 0)}
        isVirtualFolder={isVirtualPath(currentTab.path)}
        sortField={currentTab.sortField}
        sortDir={currentTab.sortDir}
        groupBy={currentTab.groupBy}
        viewMode={currentTab.viewMode}
        showHidden={showHidden}
        splitPane={splitPane}
        previewPane={previewPane}
        settingsOpen={settingsOpen}
        isTouchActive={isTouchActive}
        windowEffect={windowEffect}
        onNewFolder={handleCreateFolder}
        onNewTextFile={handleCreateTextFile}
        onQuickLookSelected={() => primarySelectedEntry && setQuickLookEntry(primarySelectedEntry)}
        onCut={handleCut}
        onCopy={handleCopy}
        onPaste={handlePaste}
        onRename={() => primarySelectedEntry && setRenamingPath(primarySelectedEntry.path)}
        onCopyPath={() => {
          if (primarySelectedEntry) {
            navigator.clipboard.writeText(primarySelectedEntry.path);
            showToast('Path copied to clipboard');
          }
        }}
        onDelete={() => handleDelete(false)}
        onConvertDocs={() => setConvertOpen(true)}
        onSortField={(f: SortField) => {
          saveFolderPref(currentTab.path, { sortField: f });
          updateTab(activePane, (t) => ({ ...t, sortField: f }));
        }}
        onSortDir={(d: SortDir) => {
          saveFolderPref(currentTab.path, { sortDir: d });
          updateTab(activePane, (t) => ({ ...t, sortDir: d }));
        }}
        onGroupBy={(g: GroupBy) => {
          saveFolderPref(currentTab.path, { groupBy: g });
          updateTab(activePane, (t) => ({ ...t, groupBy: g }));
        }}
        onViewMode={(m: ViewMode) => {
          saveFolderPref(currentTab.path, { viewMode: m });
          updateTab(activePane, (t) => ({ ...t, viewMode: m }));
        }}
        onToggleHidden={() => setShowHidden((h) => !h)}
        onToggleSplit={() => setSplitPane((s) => !s)}
        onTogglePreview={() => setPreviewPane((p) => !p)}
        onToggleSettings={() => setSettingsOpen((o) => !o)}
        onToggleTouchMode={handleToggleTouchMode}
        onCycleEffect={handleCycleEffect}
        onSelectAll={() => setActiveSelected(new Set(activeVisible.map((x) => x.path)))}
        onInvertSelection={handleInvertSelection}
        onOpenTerminal={() => api.openInTerminal(currentTab.path).catch((e) => showToast(String(e)))}
        onOpenProperties={() => primarySelectedEntry && handleProperties(primarySelectedEntry.path)}
        onOpenTidy={() => setTidyOpen(true)}
        onToggleUiStyle={handleToggleUiStyle}
      />

      <SettingsPopover
        open={settingsOpen}
        windowEffect={windowEffect}
        showHidden={showHidden}
        settings={userSettings}
        onClose={() => setSettingsOpen(false)}
        onSelectEffect={handleSelectEffect}
        onToggleHidden={() => setShowHidden((h) => !h)}
        onUpdateSettings={handleUpdateSettings}
        onToast={showToast}
      />

      <div className="workspace">
        <Sidebar
          uiStyle={userSettings.uiStyle}
          currentPath={currentTab.path}
          quickAccess={quickAccess}
          pinnedPaths={pinnedPaths}
          recentPaths={recentPaths}
          drives={drives}
          phoneStatus={phoneStatus}
          canPinCurrent={Boolean(currentTab.path && !isVirtualPath(currentTab.path))}
          isCurrentPinned={isCurrentPinned}
          onNavigate={(p) => navigateTo(p, activePane, 'jump')}
          onPinPath={handlePinAdd}
          onUnpin={handlePinToggle}
          onMovePin={handleMovePin}
          onDropFilesToPath={(srcs, dest) => handleDropEntries(srcs, dest, false)}
          onDropFilesToTrash={handleDropFilesToTrash}
          onOpenSpecial={(target) => api.openSpecialFolder(target).catch((e) => showToast(String(e)))}
          onOpenPhonePairing={() => setPhonePairingOpen(true)}
        />

        <main className="main-area">
          {!isVirtualPath(currentTab.path) && currentTab.path !== 'phone://photos' && (
            <CategoryBar
              entries={activeEntries}
              activeCategory={currentTab.categoryFilter}
              onSelectCategory={(cat: FileCategory | 'all') =>
                updateTab(activePane, (t) => ({ ...t, categoryFilter: cat }))
              }
              onOpenTidy={() => setTidyOpen(true)}
              canUndoTidy={Boolean(lastTidyUndo && lastTidyUndo.length > 0)}
              onUndoTidy={handleUndoTidy}
            />
          )}

          <div className={`panes-container ${splitPane ? 'split' : ''}`}>
            {renderPrimaryContent()}

            {splitPane && (
              <FilePane
                paneId="secondary"
                isActivePane={activePane === 'secondary'}
                path={secondaryTab.path}
                entries={visibleSecondary}
                loading={secondaryLoading}
                error={secondaryError}
                viewMode={secondaryTab.viewMode}
                sortField={secondaryTab.sortField}
                sortDir={secondaryTab.sortDir}
                groupBy={secondaryTab.groupBy}
                selectedPaths={secondarySelected}
                cutPaths={cutPathsSet}
                renamingPath={activePane === 'secondary' ? renamingPath : null}
                pinnedSet={pinnedSet}
                fileTags={fileTags}
                showExtensions={userSettings.showExtensions}
                showHoverActions={userSettings.showHoverActions}
                filterKey={secondaryFilterKey}
                onActivatePane={() => setActivePane('secondary')}
                onSelect={(sel) => setSecondarySelected(sel)}
                onOpenEntry={(entry) => handleOpenEntry(entry, 'secondary')}
                onSortChange={(f) => handleSortChange('secondary', f)}
                onContextMenu={(e, entry) =>
                  setContextMenu({ x: e.clientX, y: e.clientY, entry, paneId: 'secondary' })
                }
                onStartRename={(p) => setRenamingPath(p)}
                onRenameCommit={handleRenameCommit}
                onRenameCancel={() => setRenamingPath(null)}
                onDropEntries={handleDropEntries}
                onQuickLook={setQuickLookEntry}
                onPinToggle={handlePinToggle}
                onDoubleClickEmpty={() => handleDoubleClickEmpty('secondary')}
                navDirection={secondaryAnim.dir}
                navKey={secondaryAnim.key}
                folderSizes={folderSizes}
                isTouchActive={isTouchActive}
              />
            )}
          </div>

          {/* Intuitive Floating Multi-Select Action Bar */}
          {activeSelected.size >= 2 && !isVirtualPath(currentTab.path) && (
              <div className="multi-select-bar">
              <span className="msb-count">{activeSelected.size} selected</span>
              <div className="msb-sep" />
              <button className="msb-btn" onClick={handleCopy} title="Copy">
                <Copy size={13} />
                <span>Copy</span>
              </button>
              <button className="msb-btn" onClick={handleCut} title="Cut">
                <Scissors size={13} />
                <span>Cut</span>
              </button>
              <button className="msb-btn" onClick={handleCompressZip} title="Compress to ZIP">
                <FolderArchive size={13} />
                <span>ZIP</span>
              </button>
              {convertibleSelectedEntries.length > 0 && (
                <button
                  className="msb-btn msb-accent"
                  onClick={() => setConvertOpen(true)}
                  title="Bulk convert documents"
                >
                  <FileOutput size={13} />
                  <span>Convert</span>
                </button>
              )}
              <button className="msb-btn" onClick={() => setBatchRenameOpen(true)} title="Batch Rename">
                <Edit3 size={13} />
                <span>Rename</span>
              </button>
              <button className="msb-btn danger" onClick={() => handleDelete(false)} title="Delete">
                <Trash2 size={13} />
                <span>Delete</span>
              </button>
              <button
                className="msb-close"
                onClick={() => setActiveSelected(new Set())}
                title="Clear selection"
              >
                <X size={13} />
              </button>
            </div>
          )}
        </main>

        {previewPane && (
          <PreviewPane
            entry={primarySelectedEntry}
            selectedCount={activeSelected.size}
            selectedTotalSize={selectedTotalSize}
            activeTag={
              primarySelectedEntry ? fileTags[primarySelectedEntry.path.toLowerCase()] || null : null
            }
            isPinned={
              primarySelectedEntry ? pinnedSet.has(primarySelectedEntry.path.toLowerCase()) : false
            }
            onClose={() => setPreviewPane(false)}
            onOpenQuickLook={setQuickLookEntry}
            onOpenExternal={(e) => handleOpenEntry(e)}
            onSetTag={(color) =>
              primarySelectedEntry && handleSetTag([primarySelectedEntry.path], color)
            }
            onPinToggle={handlePinToggle}
          />
        )}
      </div>

      <StatusBar
        uiStyle={userSettings.uiStyle}
        totalCount={
          currentTab.path === 'velo://this-pc'
            ? drives.length
            : currentTab.path === 'velo://home'
            ? quickAccess.filter((q) => q.name !== 'Home').length + drives.length
            : currentTab.path === 'velo://recycle-bin'
            ? recycleStats.total
            : activeEntries.length
        }
        visibleCount={
          currentTab.path === 'velo://this-pc'
            ? drives.length
            : currentTab.path === 'velo://home'
            ? quickAccess.filter((q) => q.name !== 'Home').length + drives.length
            : currentTab.path === 'velo://recycle-bin'
            ? recycleStats.visible
            : activeVisible.length
        }
        selectedCount={
          currentTab.path === 'velo://recycle-bin' ? recycleStats.selected : activeSelected.size
        }
        selectedSize={
          currentTab.path === 'velo://recycle-bin' ? recycleStats.selectedSize : selectedTotalSize
        }
        clipboard={clipboard}
        recursiveSearch={currentTab.recursiveSearch && currentTab.filter.trim().length > 0}
        viewMode={currentTab.viewMode}
        onViewModeChange={(m) => {
          saveFolderPref(currentTab.path, { viewMode: m });
          updateTab(activePane, (t) => ({ ...t, viewMode: m }));
        }}
      />

      <ContextMenu
        menu={contextMenu}
        clipboard={clipboard}
        selectedCount={activeSelected.size}
        convertibleCount={convertibleSelectedEntries.length}
        isPinned={ctxIsPinned}
        activeTag={
          contextMenu?.entry ? fileTags[contextMenu.entry.path.toLowerCase()] || null : null
        }
        onClose={() => setContextMenu(null)}
        onOpen={(entry) => handleOpenEntry(entry)}
        onOpenWith={(entry) => api.openWithDialog(entry.path).catch((e) => showToast(String(e)))}
        onQuickLook={setQuickLookEntry}
        onCopy={handleCopy}
        onCut={handleCut}
        onPaste={handlePaste}
        onRename={(entry) => setRenamingPath(entry.path)}
        onBatchRename={() => setBatchRenameOpen(true)}
        onDuplicate={handleDuplicate}
        onConvertDocs={() => setConvertOpen(true)}
        onCompressZip={handleCompressZip}
        onCalcFolderSize={handleCalcFolderSize}
        onDelete={handleDelete}
        onCopyPath={(p) => {
          navigator.clipboard.writeText(p);
          showToast('Path copied to clipboard');
        }}
        onRevealExplorer={(p) => api.revealInExplorer(p).catch((e) => showToast(String(e)))}
        onOpenTerminal={(p) => api.openInTerminal(p).catch((e) => showToast(String(e)))}
        onPinToggle={handlePinToggle}
        onSetTag={(color) => {
          const targets =
            activeSelected.size > 0
              ? Array.from(activeSelected)
              : contextMenu?.entry
              ? [contextMenu.entry.path]
              : [];
          handleSetTag(targets, color);
        }}
        onNewFolder={handleCreateFolder}
        onExtractZip={handleExtractZip}
        onProperties={handleProperties}
        phoneName={phoneStatus?.paired ? phoneStatus.phoneName || 'Phone' : null}
        onSendToPhone={async () => {
          const targets =
            activeSelected.size > 0
              ? Array.from(activeSelected)
              : contextMenu?.entry
              ? [contextMenu.entry.path]
              : [];
          const localTargets = targets.filter((p) => !p.startsWith('phone://'));
          if (localTargets.length === 0) return;
          try {
            showToast(
              `Sending ${localTargets.length} item${localTargets.length === 1 ? '' : 's'} to ${
                phoneStatus?.phoneName || 'Phone'
              }...`
            );
            await api.sendToPhone(localTargets, 'phone://downloads');
            showToast(
              `Sent ${localTargets.length} item${localTargets.length === 1 ? '' : 's'} to ${
                phoneStatus?.phoneName || 'Phone'
              } Downloads`
            );
          } catch (e) {
            showToast(String(e));
          }
        }}
        currentPath={currentTab.path}
      />

      <QuickLookModal
        entry={quickLookEntry}
        prevEntry={quickLookPrevEntry}
        nextEntry={quickLookNextEntry}
        currentIndex={quickLookIndex}
        totalCount={activeVisible.length}
        isPinned={quickLookEntry ? pinnedSet.has(quickLookEntry.path.toLowerCase()) : false}
        onClose={() => setQuickLookEntry(null)}
        onPrev={() => stepQuickLook(-1)}
        onNext={() => stepQuickLook(1)}
        onOpenExternal={(entry) => {
          handleOpenEntry(entry);
          setQuickLookEntry(null);
        }}
        onOpenWith={(entry) => api.openWithDialog(entry.path).catch((e) => showToast(String(e)))}
        onExtractZip={handleExtractZip}
        onPinToggle={handlePinToggle}
        onToast={showToast}
      />

      {tidyOpen && (
        <TidyModal
          folderPath={currentTab.path}
          entries={activeEntries}
          onClose={() => setTidyOpen(false)}
          onExecute={handleExecuteTidy}
        />
      )}

      {batchRenameOpen && selectedEntryObjects.length > 0 && (
        <BatchRenameModal
          entries={selectedEntryObjects}
          onClose={() => setBatchRenameOpen(false)}
          onApply={handleBatchRenameApply}
        />
      )}

      {convertOpen && selectedEntryObjects.length > 0 && (
        <ConvertModal
          entries={selectedEntryObjects}
          onClose={() => setConvertOpen(false)}
          onComplete={handleConvertComplete}
        />
      )}

      <CommandPalette
        open={paletteOpen}
        uiStyle={userSettings.uiStyle}
        onClose={() => setPaletteOpen(false)}
        quickAccess={quickAccess}
        drives={drives}
        pinnedPaths={pinnedPaths}
        onNavigate={(p) => navigateTo(p, activePane, 'jump')}
        onNewFolder={handleCreateFolder}
        onToggleSplit={() => setSplitPane((s) => !s)}
        onTogglePreview={() => setPreviewPane((p) => !p)}
        onCycleEffect={handleCycleEffect}
        onToggleUiStyle={handleToggleUiStyle}
        onOpenTerminal={() => api.openInTerminal(currentTab.path).catch((e) => showToast(String(e)))}
        onOpenTidy={() => setTidyOpen(true)}
      />

      <PhonePairingModal
        open={phonePairingOpen}
        status={phoneStatus}
        onClose={() => setPhonePairingOpen(false)}
        onPaired={(next) => {
          setPhoneStatus(next);
          refreshActive();
        }}
        onToast={showToast}
      />

      {receivedTransfer && (
        <div className="transfer-toast">
          <div className="transfer-toast-top">
            <div className="transfer-toast-brand">
              <span className="fn-group-icon-fallback">
                <Smartphone size={11} />
              </span>
              <strong>Received from {receivedTransfer.phoneName}</strong>
            </div>
            <button
              className="fn-icon-btn dismiss"
              onClick={() => setReceivedTransfer(null)}
              title="Dismiss"
            >
              <X size={13} />
            </button>
          </div>
          <div
            className="transfer-drag-pill"
            draggable
            onDragStart={(e) => {
              e.dataTransfer.setData(
                'application/x-velo-paths',
                JSON.stringify([receivedTransfer.path])
              );
              e.dataTransfer.effectAllowed = 'copyMove';
            }}
            title="Drag this file straight into any folder"
          >
            <span>{receivedTransfer.name}</span>
            <span className="transfer-drag-hint">Drag to folder</span>
          </div>
          <div className="transfer-toast-actions">
            <button
              onClick={() => {
                const parent = getParentPath(receivedTransfer.path);
                if (parent) navigateTo(parent, activePane, 'jump');
                setReceivedTransfer(null);
              }}
            >
              Reveal in Folio
            </button>
            <button
              className="primary"
              onClick={() => {
                api.openFile(receivedTransfer.path).catch((e) => showToast(String(e)));
                setReceivedTransfer(null);
              }}
            >
              Open File
            </button>
          </div>
        </div>
      )}

      {toast && (
        <div
          key={toast.seq}
          className={`toast toast-${toast.kind}`}
          role="status"
          aria-live="polite"
        >
          <span className="toast-icon">
            {toast.kind === 'loading' ? (
              <Loader2 size={13} className="spin" />
            ) : toast.kind === 'error' ? (
              <AlertCircle size={13} />
            ) : (
              <Check size={13} />
            )}
          </span>
          <span className="toast-text">{toast.msg}</span>
          {toast.actionLabel && toast.onAction && (
            <button
              className="toast-action-btn"
              onClick={() => {
                const fn = toast.onAction;
                setToast(null);
                fn?.();
              }}
            >
              <RotateCcw size={11} />
              <span>{toast.actionLabel}</span>
            </button>
          )}
          <button
            className="toast-close-btn"
            onClick={() => setToast(null)}
            title="Dismiss"
          >
            <X size={12} />
          </button>
        </div>
      )}
    </div>
  );
};

export default App;
