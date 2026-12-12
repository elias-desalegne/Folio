import { useCallback, useEffect, useState } from 'react';
import { api } from '../api';
import type {
  BatchMoveItem,
  ClipboardState,
  ConvertBatchResult,
  FileEntry,
  NavDirection,
  TabState,
} from '../types';
import { isVirtualPath } from './useWorkspaceSettings';

export type ShowToastFn = (
  msg: string,
  opts?: { actionLabel?: string; onAction?: () => void; durationMs?: number }
) => void;

export interface UseFileOperationsParams {
  currentTab: TabState;
  activePane: 'primary' | 'secondary';
  showHidden: boolean;
  activeVisible: FileEntry[];
  activeSelected: Set<string>;
  selectedEntryObjects: FileEntry[];
  setActiveSelected: (sel: Set<string>) => void;
  loadPane: (pane: 'primary' | 'secondary', tab: TabState, hidden: boolean) => Promise<void>;
  refreshActive: () => void;
  navigateTo: (
    destPath: string,
    pane?: 'primary' | 'secondary',
    direction?: NavDirection
  ) => void;
  showToast: ShowToastFn;
}

export function useFileOperations({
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
}: UseFileOperationsParams) {
  const [folderSizes, setFolderSizes] = useState<Record<string, number>>({});
  const [undoStack, setUndoStack] = useState<BatchMoveItem[][]>([]);
  const [clipboard, setClipboard] = useState<ClipboardState | null>(null);
  const [renamingPath, setRenamingPath] = useState<string | null>(null);
  const [lastTidyUndo, setLastTidyUndo] = useState<BatchMoveItem[] | null>(null);

  useEffect(() => {
    setRenamingPath(null);
  }, [currentTab.path]);

  const handleOpenEntry = useCallback(
    (entry: FileEntry, pane: 'primary' | 'secondary' = activePane) => {
      if (entry.isDir) {
        navigateTo(entry.path, pane, 'in');
      } else {
        api.openFile(entry.path).catch((e) => showToast(String(e)));
      }
    },
    [activePane, navigateTo, showToast]
  );

  const handleCreateFolder = useCallback(async () => {
    if (isVirtualPath(currentTab.path)) return;
    try {
      const created = await api.createFolder(currentTab.path, 'New folder');
      await loadPane(activePane, currentTab, showHidden);
      setActiveSelected(new Set([created]));
      setRenamingPath(created);
    } catch (e) {
      showToast(String(e));
    }
  }, [currentTab, activePane, showHidden, loadPane, setActiveSelected, showToast]);

  const handleCreateTextFile = useCallback(async () => {
    if (isVirtualPath(currentTab.path)) return;
    try {
      const created = await api.createFile(currentTab.path, 'New Text Document.txt');
      await loadPane(activePane, currentTab, showHidden);
      setActiveSelected(new Set([created]));
      setRenamingPath(created);
    } catch (e) {
      showToast(String(e));
    }
  }, [currentTab, activePane, showHidden, loadPane, setActiveSelected, showToast]);

  const handleRenameCommit = useCallback(
    async (oldPath: string, newName: string) => {
      setRenamingPath(null);
      if (!newName.trim()) return;
      try {
        const renamed = await api.renameEntry(oldPath, newName.trim());
        if (renamed !== oldPath) {
          setUndoStack((prev) => [...prev.slice(-19), [{ from: renamed, to: oldPath }]]);
        }
        refreshActive();
        setActiveSelected(new Set([renamed]));
      } catch (e) {
        showToast(String(e));
      }
    },
    [refreshActive, setActiveSelected, showToast]
  );

  const handleBatchRenameApply = useCallback(
    async (renames: { oldPath: string; newName: string }[]) => {
      const undoItems: BatchMoveItem[] = [];
      for (const r of renames) {
        try {
          const renamed = await api.renameEntry(r.oldPath, r.newName);
          if (renamed !== r.oldPath) {
            undoItems.push({ from: renamed, to: r.oldPath });
          }
        } catch (e) {
          showToast(String(e));
        }
      }
      if (undoItems.length > 0) {
        setUndoStack((prev) => [...prev.slice(-19), undoItems]);
        showToast(`Renamed ${undoItems.length} items`, {
          actionLabel: 'Undo',
          onAction: () => {
            api
              .batchMove(undoItems)
              .then(() => {
                setUndoStack((prev) => prev.slice(0, -1));
                refreshActive();
                showToast(`Undid rename (${undoItems.length} items)`);
              })
              .catch((err) => showToast(String(err)));
          },
        });
      }
      refreshActive();
    },
    [refreshActive, showToast]
  );

  const handleDuplicate = useCallback(async () => {
    if (activeSelected.size === 0 || isVirtualPath(currentTab.path)) return;
    try {
      const created = await api.copyEntries(Array.from(activeSelected), currentTab.path);
      refreshActive();
      setActiveSelected(new Set(created));
      showToast(`Duplicated ${created.length} item${created.length === 1 ? '' : 's'}`);
    } catch (e) {
      showToast(String(e));
    }
  }, [activeSelected, currentTab.path, refreshActive, setActiveSelected, showToast]);

  const handleCompressZip = useCallback(async () => {
    if (activeSelected.size === 0 || isVirtualPath(currentTab.path)) return;
    const paths = Array.from(activeSelected);
    const first = selectedEntryObjects[0];
    const base =
      paths.length === 1 && first
        ? first.name.replace(/\.[^/.]+$/, '')
        : 'Archive';
    try {
      showToast('Compressing to ZIP...');
      const created = await api.compressToZip(paths, currentTab.path, base);
      refreshActive();
      setActiveSelected(new Set([created]));
      showToast(`Created ${created.split(/[\\/]/).pop()}`);
    } catch (e) {
      showToast(String(e));
    }
  }, [
    activeSelected,
    currentTab.path,
    selectedEntryObjects,
    refreshActive,
    setActiveSelected,
    showToast,
  ]);

  const handleCalcFolderSize = useCallback(
    async (entry: FileEntry) => {
      if (!entry.isDir) return;
      showToast(`Calculating size of ${entry.name}...`);
      try {
        const size = await api.calculateFolderSize(entry.path);
        setFolderSizes((prev) => ({ ...prev, [entry.path]: size }));
      } catch (e) {
        showToast(String(e));
      }
    },
    [showToast]
  );

  const handleUndo = useCallback(async () => {
    if (undoStack.length === 0) return;
    const last = undoStack[undoStack.length - 1];
    try {
      await api.batchMove(last);
      setUndoStack((prev) => prev.slice(0, -1));
      refreshActive();
      showToast(`Undid last action (${last.length} item${last.length === 1 ? '' : 's'})`);
    } catch (e) {
      showToast(String(e));
    }
  }, [undoStack, refreshActive, showToast]);

  const handleCopy = useCallback(() => {
    if (activeSelected.size === 0) return;
    const paths = Array.from(activeSelected);
    setClipboard({ mode: 'copy', paths });
    showToast(`Copied ${paths.length} item${paths.length === 1 ? '' : 's'}`);
  }, [activeSelected, showToast]);

  const handleCut = useCallback(() => {
    if (activeSelected.size === 0) return;
    const paths = Array.from(activeSelected);
    setClipboard({ mode: 'cut', paths });
    showToast(`Cut ${paths.length} item${paths.length === 1 ? '' : 's'}`);
  }, [activeSelected, showToast]);

  const handlePaste = useCallback(async () => {
    if (!clipboard || clipboard.paths.length === 0 || isVirtualPath(currentTab.path)) return;
    try {
      if (clipboard.mode === 'copy') {
        await api.copyEntries(clipboard.paths, currentTab.path);
        showToast(`Pasted ${clipboard.paths.length} item(s)`);
      } else {
        await api.moveEntries(clipboard.paths, currentTab.path);
        setClipboard(null);
        showToast(`Moved ${clipboard.paths.length} item(s)`);
      }
      refreshActive();
    } catch (e) {
      showToast(String(e));
    }
  }, [clipboard, currentTab.path, refreshActive, showToast]);

  const handleDelete = useCallback(
    async (permanent: boolean) => {
      if (activeSelected.size === 0) return;
      const paths = Array.from(activeSelected);
      if (permanent) {
        const ok = window.confirm(
          `Permanently delete ${paths.length} item${paths.length === 1 ? '' : 's'}? This cannot be undone.`
        );
        if (!ok) return;
      }
      try {
        await api.deleteEntries(paths, permanent);
        setActiveSelected(new Set());
        refreshActive();
        showToast(
          permanent
            ? `Permanently deleted ${paths.length} item(s)`
            : `Moved ${paths.length} item(s) to Recycle Bin`
        );
      } catch (e) {
        showToast(String(e));
      }
    },
    [activeSelected, setActiveSelected, refreshActive, showToast]
  );

  const handleDropFilesToTrash = useCallback(
    async (sourcePaths: string[]) => {
      if (sourcePaths.length === 0) return;
      try {
        await api.deleteEntries(sourcePaths, false);
        setActiveSelected(new Set());
        refreshActive();
        showToast(
          `Moved ${sourcePaths.length} item${sourcePaths.length === 1 ? '' : 's'} to Recycle Bin`
        );
      } catch (e) {
        showToast(String(e));
      }
    },
    [setActiveSelected, refreshActive, showToast]
  );

  const handleConvertComplete = useCallback(
    (res: ConvertBatchResult) => {
      refreshActive();
      const created = res.succeeded
        .map((s) => s.outputPath)
        .filter((p): p is string => Boolean(p));
      if (created.length > 0) {
        setActiveSelected(new Set(created));
      }
      if (res.failed.length === 0 && res.succeeded.length > 0) {
        showToast(
          `Converted ${res.succeeded.length} document${res.succeeded.length === 1 ? '' : 's'}`
        );
      } else if (res.succeeded.length > 0) {
        showToast(`Converted ${res.succeeded.length}, ${res.failed.length} failed`);
      }
    },
    [refreshActive, setActiveSelected, showToast]
  );

  const handleDropEntries = useCallback(
    async (sourcePaths: string[], destDir: string, copy = false) => {
      if (isVirtualPath(destDir)) return;
      try {
        if (copy) {
          await api.copyEntries(sourcePaths, destDir);
          showToast(`Copied ${sourcePaths.length} item(s)`);
        } else {
          await api.moveEntries(sourcePaths, destDir);
          showToast(`Moved ${sourcePaths.length} item(s)`);
        }
        refreshActive();
      } catch (e) {
        showToast(String(e));
      }
    },
    [refreshActive, showToast]
  );

  const handleExecuteTidy = useCallback(
    async (moves: BatchMoveItem[]) => {
      try {
        const undoMap = await api.batchMove(moves);
        setLastTidyUndo(undoMap);
        refreshActive();
        showToast(`Organized ${undoMap.length} files cleanly`, {
          actionLabel: 'Undo',
          onAction: () => {
            api
              .batchMove(undoMap)
              .then(() => {
                setLastTidyUndo(null);
                refreshActive();
                showToast('Restored files to their original locations');
              })
              .catch((err) => showToast(String(err)));
          },
        });
      } catch (e) {
        showToast(String(e));
      }
    },
    [refreshActive, showToast]
  );

  const handleUndoTidy = useCallback(async () => {
    if (!lastTidyUndo || lastTidyUndo.length === 0) return;
    try {
      await api.batchMove(lastTidyUndo);
      setLastTidyUndo(null);
      refreshActive();
      showToast('Restored files to their original locations');
    } catch (e) {
      showToast(String(e));
    }
  }, [lastTidyUndo, refreshActive, showToast]);

  const handleExtractZip = useCallback(
    async (entry: FileEntry) => {
      try {
        await api.extractZip(entry.path);
        refreshActive();
        showToast(`Extracted ${entry.name}`);
      } catch (e) {
        showToast(String(e));
      }
    },
    [refreshActive, showToast]
  );

  const handleInvertSelection = useCallback(() => {
    const next = new Set<string>();
    for (const e of activeVisible) {
      if (!activeSelected.has(e.path)) next.add(e.path);
    }
    setActiveSelected(next);
  }, [activeVisible, activeSelected, setActiveSelected]);

  const handleProperties = useCallback(
    (path: string) => {
      api.showNativeProperties(path).catch((e) => showToast(String(e)));
    },
    [showToast]
  );

  return {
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
  };
}
