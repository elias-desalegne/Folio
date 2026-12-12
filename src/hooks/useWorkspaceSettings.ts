import { useCallback, useEffect, useRef, useState } from 'react';
import type {
  FileTagColor,
  GroupBy,
  SortDir,
  SortField,
  TabState,
  UserSettings,
  ViewMode,
  WindowEffect,
} from '../types';
import { api } from '../api';

export const PINNED_STORAGE_KEY = 'velo.pinnedPaths.v1';
export const EFFECT_STORAGE_KEY = 'velo.windowEffect.v1';
export const TAGS_STORAGE_KEY = 'velo.fileTags.v1';
export const RECENT_STORAGE_KEY = 'velo.recentPaths.v1';
export const SETTINGS_STORAGE_KEY = 'velo.userSettings.v1';
export const FOLDER_PREFS_STORAGE_KEY = 'velo.folderPrefs.v1';

export interface FolderViewPrefs {
  viewMode: ViewMode;
  sortField: SortField;
  sortDir: SortDir;
  groupBy: GroupBy;
}

export const DEFAULT_SETTINGS: UserSettings = {
  uiStyle: 'folio',
  glassOpacity: 0.15,
  showExtensions: true,
  doubleClickEmptyGoesBack: true,
  showHoverActions: true,
  touchMode: 'auto',
};

export function normalizeFolderPrefKey(p: string): string {
  return p.trim().replace(/[\\/]+$/, '').toLowerCase();
}

export function loadFolderPrefsMap(): Record<string, Partial<FolderViewPrefs>> {
  try {
    return JSON.parse(localStorage.getItem(FOLDER_PREFS_STORAGE_KEY) || '{}');
  } catch {
    return {};
  }
}

export function resolveFolderPrefs(
  path: string,
  prefsMap: Record<string, Partial<FolderViewPrefs>>
): FolderViewPrefs {
  const key = normalizeFolderPrefKey(path);
  const saved = key ? prefsMap[key] : undefined;
  const defaultView: ViewMode = key === 'phone://photos' ? 'large' : 'details';
  return {
    viewMode: saved?.viewMode || defaultView,
    sortField: saved?.sortField || 'modified',
    sortDir: saved?.sortDir || 'desc',
    groupBy: saved?.groupBy || 'none',
  };
}

export function createTab(
  path: string,
  prefsMap: Record<string, Partial<FolderViewPrefs>> = loadFolderPrefsMap()
): TabState {
  const prefs = resolveFolderPrefs(path, prefsMap);
  return {
    id: `tab-${Date.now()}-${Math.random().toString(36).slice(2, 7)}`,
    path,
    history: [path],
    historyIndex: 0,
    navDirection: 'jump',
    navVersion: 0,
    filter: '',
    categoryFilter: 'all',
    recursiveSearch: false,
    viewMode: prefs.viewMode,
    sortField: prefs.sortField,
    sortDir: prefs.sortDir,
    groupBy: prefs.groupBy,
  };
}

export function isVirtualPath(p: string): boolean {
  return p.startsWith('velo://') || p === 'phone://home';
}

export function useWorkspaceSettings(showToast: (msg: string) => void) {
  const folderPrefsRef = useRef<Record<string, Partial<FolderViewPrefs>>>(loadFolderPrefsMap());

  const saveFolderPref = useCallback(
    (folderPath: string, patch: Partial<FolderViewPrefs>) => {
      const key = normalizeFolderPrefKey(folderPath);
      if (!key) return;
      const nextMap = {
        ...folderPrefsRef.current,
        [key]: {
          ...(folderPrefsRef.current[key] || {}),
          ...patch,
        },
      };
      folderPrefsRef.current = nextMap;
      try {
        localStorage.setItem(FOLDER_PREFS_STORAGE_KEY, JSON.stringify(nextMap));
      } catch {
        // ignore quota errors
      }
    },
    []
  );

  const [pinnedPaths, setPinnedPaths] = useState<string[]>(() => {
    try {
      return JSON.parse(localStorage.getItem(PINNED_STORAGE_KEY) || '[]');
    } catch {
      return [];
    }
  });

  const [windowEffect, setWindowEffect] = useState<WindowEffect>(() => {
    return (localStorage.getItem(EFFECT_STORAGE_KEY) as WindowEffect) || 'acrylic';
  });

  const [fileTags, setFileTags] = useState<Record<string, FileTagColor>>(() => {
    try {
      return JSON.parse(localStorage.getItem(TAGS_STORAGE_KEY) || '{}');
    } catch {
      return {};
    }
  });

  const [recentPaths, setRecentPaths] = useState<string[]>(() => {
    try {
      return JSON.parse(localStorage.getItem(RECENT_STORAGE_KEY) || '[]');
    } catch {
      return [];
    }
  });

  const [userSettings, setUserSettings] = useState<UserSettings>(() => {
    try {
      return {
        ...DEFAULT_SETTINGS,
        ...JSON.parse(localStorage.getItem(SETTINGS_STORAGE_KEY) || '{}'),
      };
    } catch {
      return DEFAULT_SETTINGS;
    }
  });

  const [settingsOpen, setSettingsOpen] = useState(false);
  const [touchDetected, setTouchDetected] = useState(false);

  useEffect(() => {
    const onPointerDown = (e: PointerEvent) => {
      if (e.pointerType === 'touch') {
        setTouchDetected(true);
      } else if (e.pointerType === 'mouse') {
        setTouchDetected(false);
      }
    };
    window.addEventListener('pointerdown', onPointerDown, { passive: true });
    return () => window.removeEventListener('pointerdown', onPointerDown);
  }, []);

  const isTouchActive =
    userSettings.touchMode === 'on' ||
    (userSettings.touchMode !== 'off' && touchDetected);

  const recordRecentPath = useCallback((path: string) => {
    if (!path || isVirtualPath(path)) return;
    setRecentPaths((prev) => {
      const lower = path.toLowerCase();
      const filtered = prev.filter((p) => p.toLowerCase() !== lower);
      const next = [path, ...filtered].slice(0, 8);
      localStorage.setItem(RECENT_STORAGE_KEY, JSON.stringify(next));
      return next;
    });
  }, []);

  const handlePinToggle = useCallback(
    (p: string) => {
      if (!p || isVirtualPath(p)) return;
      setPinnedPaths((prev) => {
        const exists = prev.some((x) => x.toLowerCase() === p.toLowerCase());
        const next = exists
          ? prev.filter((x) => x.toLowerCase() !== p.toLowerCase())
          : [...prev, p];
        localStorage.setItem(PINNED_STORAGE_KEY, JSON.stringify(next));
        showToast(exists ? 'Unpinned from sidebar' : 'Pinned to sidebar');
        return next;
      });
    },
    [showToast]
  );

  const handlePinAdd = useCallback(
    (p: string) => {
      if (!p || isVirtualPath(p)) return;
      setPinnedPaths((prev) => {
        if (prev.some((x) => x.toLowerCase() === p.toLowerCase())) return prev;
        const next = [...prev, p];
        localStorage.setItem(PINNED_STORAGE_KEY, JSON.stringify(next));
        showToast('Pinned folder to sidebar');
        return next;
      });
    },
    [showToast]
  );

  const handleMovePin = useCallback((p: string, delta: -1 | 1) => {
    setPinnedPaths((prev) => {
      const idx = prev.findIndex((x) => x.toLowerCase() === p.toLowerCase());
      const target = idx + delta;
      if (idx < 0 || target < 0 || target >= prev.length) return prev;
      const next = [...prev];
      const [item] = next.splice(idx, 1);
      next.splice(target, 0, item);
      localStorage.setItem(PINNED_STORAGE_KEY, JSON.stringify(next));
      return next;
    });
  }, []);

  const handleSetTag = useCallback(
    (paths: string[], color: FileTagColor | null) => {
      if (paths.length === 0) return;
      setFileTags((prev) => {
        const next = { ...prev };
        for (const p of paths) {
          const key = p.toLowerCase();
          if (color) next[key] = color;
          else delete next[key];
        }
        localStorage.setItem(TAGS_STORAGE_KEY, JSON.stringify(next));
        return next;
      });
      showToast(
        color ? `Tagged ${paths.length} item${paths.length === 1 ? '' : 's'}` : 'Cleared tag'
      );
    },
    [showToast]
  );

  const handleSelectEffect = useCallback((next: WindowEffect) => {
    setWindowEffect(next);
    localStorage.setItem(EFFECT_STORAGE_KEY, next);
    api.setWindowEffect(next).catch(() => {});
  }, []);

  const handleUpdateSettings = useCallback((patch: Partial<UserSettings>) => {
    setUserSettings((prev) => {
      const next = { ...prev, ...patch };
      localStorage.setItem(SETTINGS_STORAGE_KEY, JSON.stringify(next));
      return next;
    });
  }, []);

  const handleToggleUiStyle = useCallback(() => {
    setUserSettings((prev) => {
      const nextStyle: UserSettings['uiStyle'] =
        prev.uiStyle === 'classic-explorer' ? 'folio' : 'classic-explorer';
      const next: UserSettings = { ...prev, uiStyle: nextStyle };
      localStorage.setItem(SETTINGS_STORAGE_KEY, JSON.stringify(next));
      showToast(
        nextStyle === 'classic-explorer'
          ? 'Switched to Windows 11 Explorer Chrome'
          : 'Switched to Folio Modern UI'
      );
      return next;
    });
  }, [showToast]);

  const handleToggleTouchMode = useCallback(() => {
    setUserSettings((prev) => {
      const currentlyActive =
        prev.touchMode === 'on' || (prev.touchMode !== 'off' && touchDetected);
      const nextMode: UserSettings['touchMode'] = currentlyActive ? 'off' : 'on';
      const next: UserSettings = { ...prev, touchMode: nextMode };
      localStorage.setItem(SETTINGS_STORAGE_KEY, JSON.stringify(next));
      showToast(
        nextMode === 'on'
          ? 'Touch-Friendly Mode enabled · Single-tap opens items'
          : 'Mouse Precision Mode enabled'
      );
      return next;
    });
  }, [touchDetected, showToast]);

  const handleCycleEffect = useCallback(() => {
    const order: WindowEffect[] = ['acrylic', 'mica', 'tabbed', 'solid'];
    const next = order[(order.indexOf(windowEffect) + 1) % order.length];
    handleSelectEffect(next);
  }, [windowEffect, handleSelectEffect]);

  return {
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
  };
}
