import { useEffect, useRef } from 'react';
import type React from 'react';
import type { FileEntry, TabState } from '../types';

export interface UseGlobalShortcutsParams {
  quickLookEntry: FileEntry | null;
  setQuickLookEntry: React.Dispatch<React.SetStateAction<FileEntry | null>>;
  stepQuickLook: (delta: number) => void;
  handleOpenEntry: (entry: FileEntry, pane?: 'primary' | 'secondary') => void;
  activePane: 'primary' | 'secondary';
  updateTab: (pane: 'primary' | 'secondary', updater: (t: TabState) => TabState) => void;
  searchInputRef: React.RefObject<HTMLInputElement | null>;
  setPaletteOpen: React.Dispatch<React.SetStateAction<boolean>>;
  setPathInputTrigger: React.Dispatch<React.SetStateAction<number>>;
  handleNewTab: () => void;
  handleCloseTab: (id: string) => void;
  activeTabId: string;
  setSplitPane: React.Dispatch<React.SetStateAction<boolean>>;
  setPreviewPane: React.Dispatch<React.SetStateAction<boolean>>;
  setShowHidden: React.Dispatch<React.SetStateAction<boolean>>;
  handleCreateFolder: () => void;
  goBack: (pane?: 'primary' | 'secondary') => void;
  goForward: (pane?: 'primary' | 'secondary') => void;
  goUp: (pane?: 'primary' | 'secondary') => void;
  refreshActive: () => void;
  paletteOpen: boolean;
  tidyOpen: boolean;
  convertOpen: boolean;
  primarySelectedEntry: FileEntry | null;
  activeSelected: Set<string>;
  setActiveSelected: (sel: Set<string>) => void;
  setBatchRenameOpen: React.Dispatch<React.SetStateAction<boolean>>;
  setRenamingPath: (path: string | null) => void;
  handleProperties: (path: string) => void;
  handleDuplicate: () => void;
  handleUndo: () => void;
  handleDelete: (permanent: boolean) => void;
  activeVisible: FileEntry[];
  handleCopy: () => void;
  handleCut: () => void;
  handlePaste: () => void;
}

export function useGlobalShortcuts({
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
}: UseGlobalShortcutsParams) {
  const typeAheadRef = useRef<{ buffer: string; timer: number | null }>({
    buffer: '',
    timer: null,
  });

  // Global keyboard shortcuts + Explorer type-ahead jump
  useEffect(() => {
    const onKeyDown = (e: KeyboardEvent) => {
      const target = e.target as HTMLElement | null;
      const isInput =
        target &&
        (target.tagName === 'INPUT' ||
          target.tagName === 'TEXTAREA' ||
          target.isContentEditable);

      if (quickLookEntry) {
        if (e.key === 'Escape') {
          e.preventDefault();
          if (isInput && target) {
            target.blur();
          } else {
            setQuickLookEntry(null);
          }
          return;
        }
        if (isInput) return;
        if (e.key === ' ') {
          e.preventDefault();
          setQuickLookEntry(null);
        } else if (e.key === 'ArrowRight' || e.key === 'ArrowDown') {
          e.preventDefault();
          stepQuickLook(1);
        } else if (e.key === 'ArrowLeft' || e.key === 'ArrowUp') {
          e.preventDefault();
          stepQuickLook(-1);
        } else if (e.key === 'Enter') {
          e.preventDefault();
          handleOpenEntry(quickLookEntry);
          setQuickLookEntry(null);
        }
        return;
      }

      if (e.ctrlKey && e.key.toLowerCase() === 'k') {
        e.preventDefault();
        setPaletteOpen((p) => !p);
        return;
      }
      if (e.ctrlKey && e.key.toLowerCase() === 'l') {
        e.preventDefault();
        setPathInputTrigger((n) => n + 1);
        return;
      }
      if (e.ctrlKey && e.shiftKey && e.key.toLowerCase() === 'f') {
        e.preventDefault();
        updateTab(activePane, (t) => ({ ...t, recursiveSearch: true }));
        searchInputRef.current?.focus();
        searchInputRef.current?.select();
        return;
      }
      if (e.ctrlKey && e.key.toLowerCase() === 'f') {
        e.preventDefault();
        searchInputRef.current?.focus();
        searchInputRef.current?.select();
        return;
      }
      if (e.ctrlKey && e.key.toLowerCase() === 't') {
        e.preventDefault();
        handleNewTab();
        return;
      }
      if (e.ctrlKey && e.key.toLowerCase() === 'w') {
        e.preventDefault();
        handleCloseTab(activeTabId);
        return;
      }
      if (e.ctrlKey && e.key === '\\') {
        e.preventDefault();
        setSplitPane((s) => !s);
        return;
      }
      if (e.altKey && e.key.toLowerCase() === 'p') {
        e.preventDefault();
        setPreviewPane((p) => !p);
        return;
      }
      if (e.altKey && e.key === 'Enter' && primarySelectedEntry) {
        e.preventDefault();
        handleProperties(primarySelectedEntry.path);
        return;
      }
      if (e.ctrlKey && e.key.toLowerCase() === 'h') {
        e.preventDefault();
        setShowHidden((h) => !h);
        return;
      }
      if (e.ctrlKey && e.shiftKey && e.key.toLowerCase() === 'n') {
        e.preventDefault();
        handleCreateFolder();
        return;
      }
      if (e.altKey && e.key === 'ArrowLeft') {
        e.preventDefault();
        goBack();
        return;
      }
      if (e.altKey && e.key === 'ArrowRight') {
        e.preventDefault();
        goForward();
        return;
      }
      if (e.altKey && e.key === 'ArrowUp') {
        e.preventDefault();
        goUp();
        return;
      }
      if (e.key === 'F5') {
        e.preventDefault();
        refreshActive();
        return;
      }

      if (isInput || paletteOpen || tidyOpen || convertOpen) return;

      if (e.key === ' ') {
        if (primarySelectedEntry) {
          e.preventDefault();
          setQuickLookEntry(primarySelectedEntry);
        }
        return;
      }

      if (e.key === 'Enter' && primarySelectedEntry) {
        e.preventDefault();
        handleOpenEntry(primarySelectedEntry);
        return;
      }

      if (e.key === 'Backspace') {
        e.preventDefault();
        goBack();
        return;
      }

      if (e.key === 'F2') {
        if (activeSelected.size > 1) {
          e.preventDefault();
          setBatchRenameOpen(true);
        } else if (primarySelectedEntry) {
          e.preventDefault();
          setRenamingPath(primarySelectedEntry.path);
        }
        return;
      }

      if (e.ctrlKey && e.key.toLowerCase() === 'd') {
        e.preventDefault();
        handleDuplicate();
        return;
      }

      if (e.ctrlKey && e.key.toLowerCase() === 'z') {
        e.preventDefault();
        handleUndo();
        return;
      }

      if (e.key === 'Delete') {
        e.preventDefault();
        handleDelete(e.shiftKey);
        return;
      }

      if (e.ctrlKey && e.key.toLowerCase() === 'a') {
        e.preventDefault();
        setActiveSelected(new Set(activeVisible.map((x) => x.path)));
        return;
      }

      if (e.ctrlKey && e.key.toLowerCase() === 'c') {
        e.preventDefault();
        handleCopy();
        return;
      }

      if (e.ctrlKey && e.key.toLowerCase() === 'x') {
        e.preventDefault();
        handleCut();
        return;
      }

      if (e.ctrlKey && e.key.toLowerCase() === 'v') {
        e.preventDefault();
        handlePaste();
        return;
      }

      if (e.key === 'ArrowDown' || e.key === 'ArrowUp') {
        if (activeVisible.length === 0) return;
        e.preventDefault();
        const delta = e.key === 'ArrowDown' ? 1 : -1;
        const currIdx = primarySelectedEntry
          ? activeVisible.findIndex((x) => x.path === primarySelectedEntry.path)
          : -1;
        const nextIdx =
          currIdx === -1
            ? delta > 0
              ? 0
              : activeVisible.length - 1
            : Math.max(0, Math.min(activeVisible.length - 1, currIdx + delta));
        setActiveSelected(new Set([activeVisible[nextIdx].path]));
        return;
      }

      // Windows Explorer type-ahead jump when typing plain characters
      if (e.key.length === 1 && !e.ctrlKey && !e.altKey && !e.metaKey) {
        const ta = typeAheadRef.current;
        if (ta.timer) window.clearTimeout(ta.timer);
        ta.buffer = (ta.buffer + e.key).toLowerCase();
        ta.timer = window.setTimeout(() => {
          ta.buffer = '';
        }, 700);
        const match = activeVisible.find((x) => x.name.toLowerCase().startsWith(ta.buffer));
        if (match) {
          setActiveSelected(new Set([match.path]));
        }
      }
    };

    window.addEventListener('keydown', onKeyDown);
    return () => window.removeEventListener('keydown', onKeyDown);
  }, [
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
    handleDelete,
    handleProperties,
    handleDuplicate,
    handleUndo,
    activeVisible,
    handleCopy,
    handleCut,
    handlePaste,
  ]);

  // Native mouse side-buttons (Back / Forward)
  useEffect(() => {
    const onMouseUp = (e: MouseEvent) => {
      if (e.button === 3) {
        e.preventDefault();
        goBack();
      } else if (e.button === 4) {
        e.preventDefault();
        goForward();
      }
    };
    window.addEventListener('mouseup', onMouseUp);
    return () => window.removeEventListener('mouseup', onMouseUp);
  }, [goBack, goForward]);
}
